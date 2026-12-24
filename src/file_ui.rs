//! Native Windows dialogs and clipboard. No file transfer is performed here.
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{GlobalFree, HWND},
        System::{DataExchange::*, Memory::*},
        UI::Controls::Dialogs::*,
    },
};

const CF_UNICODETEXT: u32 = 13;
const MAX_SUGGESTION: usize = 180;

fn device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

// Remote names are hints only. Prevent shell expansion, device names, NTFS
// streams and Unicode formatting marks that could disguise the extension.
fn suggestion(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = leaf.chars().map(|c| {
        if c.is_control() || matches!(c,
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '%' | '\u{ad}' | '\u{61c}' |
            '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        ) { '_' } else { c }
    }).collect();
    let name = cleaned
        .trim_start()
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if name.is_empty() {
        return "Файл".into();
    }
    let suffix = name
        .rfind('.')
        .map(|i| &name[i..])
        .filter(|s| s.encode_utf16().count() <= 24)
        .unwrap_or("");
    let mut budget = MAX_SUGGESTION - 1 - suffix.encode_utf16().count();
    let mut out = String::new();
    for c in name[..name.len() - suffix.len()].chars() {
        if c.len_utf16() > budget {
            break;
        }
        budget -= c.len_utf16();
        out.push(c);
    }
    out.push_str(suffix);
    out.truncate(
        out.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
            .len(),
    );
    if out.is_empty() {
        return "Файл".into();
    }
    if device_name(&out) {
        out.insert(0, '_');
    }
    out
}

unsafe fn dialog(hwnd: HWND, save_as: Option<&str>,initial:Option<&str>,overwrite_prompt:bool) -> Result<Option<Vec<String>>, String> {
    let mut file = vec![0u16; 32768];
    if let Some(name) = save_as {
        for (dst, unit) in file.iter_mut().zip(suggestion(name).encode_utf16()) {
            *dst = unit;
        }
    }
    let save = save_as.is_some();
    let dir=initial.map(|p|p.encode_utf16().chain([0]).collect::<Vec<_>>());
    let mut params = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrTitle: if save {
            w!("Сохранить файл как")
        } else {
            w!("Выбрать файл для отправки")
        },
        lpstrInitialDir:dir.as_ref().map_or(std::ptr::null(),|p|p.as_ptr()),
        lpstrFilter: w!("Все файлы (*.*)\0*.*\0"),
        nFilterIndex: 1,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY
            | OFN_PATHMUSTEXIST
            | OFN_DONTADDTORECENT
            | OFN_NODEREFERENCELINKS
            | if save {
                (if overwrite_prompt{OFN_OVERWRITEPROMPT}else{0}) | OFN_NOREADONLYRETURN | OFN_NOTESTFILECREATE
            } else {
                OFN_FILEMUSTEXIST | OFN_ALLOWMULTISELECT
            },
        ..std::mem::zeroed()
    };
    let ok = if save {
        GetSaveFileNameW(&mut params)
    } else {
        GetOpenFileNameW(&mut params)
    };
    if ok == 0 {
        return match CommDlgExtendedError() {
            0 => Ok(None),
            FNERR_BUFFERTOOSMALL => Err("Путь к файлу слишком длинный.".into()),
            FNERR_INVALIDFILENAME => Err("Windows не принимает это имя файла.".into()),
            code => Err(format!(
                "Не удалось открыть окно выбора файла. Код Windows {code}."
            )),
        };
    }
    let len = file
        .iter()
        .position(|&w| w == 0)
        .ok_or("Windows вернула неполный путь к файлу.")?;
    let path =
        String::from_utf16(&file[..len]).map_err(|_| "Не удалось прочитать путь к файлу.")?;
    let p = std::path::Path::new(&path);
    if !save && file.get(len + 1).is_some_and(|&n| n != 0) {
        let mut list = Vec::new();
        for raw in file[len + 1..]
            .split(|&n| n == 0)
            .take_while(|r| !r.is_empty())
        {
            let name = String::from_utf16(raw).map_err(|_| "Неверный путь")?;
            if !p.is_absolute()
                || name.contains([':', '/', '\\'])
                || device_name(&name)
                || matches!(name.as_str(), "." | "..")
            {
                return Err("Недопустимый путь".into());
            }
            list.push(p.join(name).to_string_lossy().into_owned());
        }
        return Ok(Some(list));
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Укажите имя файла.")?;
    if !p.is_absolute() || name.contains(':') || device_name(name) {
        return Err("Выберите обычный файл.".into());
    }
    Ok(Some(vec![path]))
}

/// # Safety
/// Pass the live owning window on its GUI thread. The dialog runs a modal loop.
pub unsafe fn pick(hwnd: HWND) -> Result<Option<Vec<String>>, String> {
    dialog(hwnd, None,None,false)
}


struct ProgramGuard<'a>{valid:&'a dyn Fn()->bool}
unsafe extern "system" fn program_hook(hwnd:HWND,msg:u32,_wp:usize,lp:isize)->usize{
 use windows_sys::Win32::UI::WindowsAndMessaging::*;
 if msg==WM_INITDIALOG{let params=&*(lp as *const OPENFILENAMEW);SetWindowLongPtrW(hwnd,GWLP_USERDATA,params.lCustData);if SetTimer(hwnd,1,100,None)==0{PostMessageW(GetParent(hwnd),WM_COMMAND,IDCANCEL as usize,0);}return 0}
 if msg==WM_TIMER{let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const ProgramGuard;if let Some(g)=ptr.as_ref(){if !(g.valid)(){PostMessageW(GetParent(hwnd),WM_COMMAND,IDCANCEL as usize,0);}}}
 if msg==WM_DESTROY{KillTimer(hwnd,1);}0
}
pub unsafe fn pick_program(hwnd:HWND,valid:&dyn Fn()->bool)->Result<Option<String>,String>{
 if !valid(){return Ok(None)}let guard=ProgramGuard{valid};
 let mut file=vec![0u16;32768];let mut params=OPENFILENAMEW{lStructSize:std::mem::size_of::<OPENFILENAMEW>()as u32,hwndOwner:hwnd,lpstrTitle:w!("Выбрать программу (.exe)"),lpstrFilter:w!("Программы (*.exe)\0*.exe\0"),nFilterIndex:1,lpstrFile:file.as_mut_ptr(),nMaxFile:file.len()as u32,Flags:OFN_EXPLORER|OFN_ENABLEHOOK|OFN_NOCHANGEDIR|OFN_FILEMUSTEXIST|OFN_PATHMUSTEXIST|OFN_NODEREFERENCELINKS|OFN_DONTADDTORECENT,lCustData:&guard as *const ProgramGuard as isize,lpfnHook:Some(program_hook),..std::mem::zeroed()};
 if GetOpenFileNameW(&mut params)==0{let e=CommDlgExtendedError();return if e==0{Ok(None)}else{Err(format!("Не удалось выбрать программу: {e}"))}}
 if !valid(){return Ok(None)}let len=file.iter().position(|u|*u==0).ok_or("Недопустимый путь")?;Ok(Some(String::from_utf16(&file[..len]).map_err(|_|"Недопустимый путь")?))
}
/// # Safety
/// Pass the live owning window on its GUI thread. The dialog runs a modal loop.
pub unsafe fn destination(hwnd: HWND, name: &str) -> Result<Option<String>, String> {
    Ok(dialog(hwnd, Some(name),None,true)?.and_then(|mut v| v.pop()))
}

pub unsafe fn folder(owner:HWND,title:&str)->Result<Option<String>,String>{
    use windows::{core::PCWSTR,Win32::{Foundation::HWND as ComHwnd,System::Com::{CoCreateInstance,CoTaskMemFree,CLSCTX_INPROC_SERVER},UI::Shell::{IFileOpenDialog,FileOpenDialog,FOS_PICKFOLDERS,FOS_FORCEFILESYSTEM,FOS_PATHMUSTEXIST,FOS_NOCHANGEDIR,SIGDN_FILESYSPATH}}};
    let dialog:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER).map_err(|e|e.to_string())?;
    let options=dialog.GetOptions().map_err(|e|e.to_string())?;dialog.SetOptions(options|FOS_PICKFOLDERS|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_NOCHANGEDIR).map_err(|e|e.to_string())?;
    let wide=title.encode_utf16().chain([0]).collect::<Vec<_>>();dialog.SetTitle(PCWSTR(wide.as_ptr())).map_err(|e|e.to_string())?;
    if let Err(e)=dialog.Show(ComHwnd(owner.cast())){if e.code().0 as u32==0x800704c7{return Ok(None)}return Err(e.to_string())}
    let p=dialog.GetResult().and_then(|v|v.GetDisplayName(SIGDN_FILESYSPATH)).map_err(|e|e.to_string())?;
    let path=p.to_string().map_err(|_|"Некорректный путь папки".to_owned());CoTaskMemFree(Some(p.0.cast()));path.map(Some)
}
pub unsafe fn destination_in(hwnd:HWND,name:&str,initial:Option<&str>)->Result<Option<String>,String>{Ok(dialog(hwnd,Some(name),initial,false)?.and_then(|mut v|v.pop()))}

/// # Safety
/// Pass the live owning window on its GUI thread.
pub unsafe fn clipboard(hwnd: HWND, text: &str) -> Result<(), String> {
    if hwnd.is_null() || text.is_empty() || text.contains('\0') {
        return Err("Этот текст нельзя скопировать в буфер обмена.".into());
    }
    // Prepare the movable block before opening or clearing the clipboard.
    let mut wide = Vec::with_capacity(text.len() + 1);
    for unit in text.encode_utf16() {
        if unit == 10 && wide.last() != Some(&13) {
            wide.push(13);
        }
        wide.push(unit);
    }
    wide.push(0);
    let block = GlobalAlloc(
        GMEM_MOVEABLE | GMEM_ZEROINIT,
        std::mem::size_of_val(wide.as_slice()),
    );
    if block.is_null() {
        return Err("Недостаточно памяти для копирования текста.".into());
    }
    let dst = GlobalLock(block).cast::<u16>();
    if dst.is_null() {
        GlobalFree(block);
        return Err("Не удалось подготовить текст для копирования.".into());
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
    GlobalUnlock(block);
    if OpenClipboard(hwnd) == 0 {
        GlobalFree(block);
        return Err("Буфер обмена занят. Повторите попытку.".into());
    }
    let transferred = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, block).is_null();
    CloseClipboard();
    if !transferred {
        GlobalFree(block);
        return Err("Не удалось скопировать текст в буфер обмена.".into());
    }
    // The operating system now owns block.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_single_leaf_is_offered() {
        assert_eq!(suggestion(r"..\..\folder/Фото 01.png"), "Фото 01.png");
        assert_eq!(suggestion(r"\\server\share\report.pdf"), "report.pdf");
        assert_eq!(suggestion("a:b?c*%.txt"), "a_b_c__.txt");
        assert_eq!(suggestion("  a\0b\u{202e}.txt.  "), "a_b_.txt");
        for invalid in ["", "  ", ".", "..", ". . . ", r"folder\"] {
            assert_eq!(suggestion(invalid), "Файл");
        }
    }
    #[test]
    fn windows_device_names_are_not_used() {
        for name in [
            "NUL",
            "NuL.tar.gz",
            "CON .txt",
            "PRN",
            "aux.pdf",
            "COM9",
            "LPT².doc",
            "conout$",
        ] {
            assert_eq!(suggestion(name), format!("_{name}"));
        }
        for ordinary in ["COM10.txt", "Копия 1.zip", ".gitignore", "Фото 🎞.png"] {
            assert_eq!(suggestion(ordinary), ordinary);
        }
    }
    #[test]
    fn truncation_preserves_extension_and_surrogate_pairs() {
        let safe = suggestion(&format!("{}.webp", "📁".repeat(200)));
        assert!(safe.encode_utf16().count() <= MAX_SUGGESTION);
        assert!(safe.ends_with(".webp"));
        assert!(!safe.contains('\u{fffd}'));
    }
}
