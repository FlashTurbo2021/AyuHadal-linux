//! Shared wording for the client and the standalone installer.
use crate::update_data::Version;
use std::{fs, os::windows::fs::MetadataExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const MIB: u128 = 1 << 20;
fn decimal(tenths: u128) -> String {
    format!("{},{}", tenths / 10, tenths % 10)
}

pub fn package_size(bytes: u64) -> String {
    decimal((u128::from(bytes) * 10).div_ceil(MIB))
}

/// The denominator is rounded up. Until all bytes arrive the numerator
/// is rounded down, including the last partial tenth of a MiB.
pub fn progress(done: u64, total: u64) -> String {
    let full = package_size(total);
    let received = if done >= total {
        full.clone()
    } else {
        decimal(u128::from(done) * 10 / MIB)
    };
    format!("{received} из {full} МиБ")
}

pub fn percent(done: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    (100 * u128::from(done.min(total)) / u128::from(total)) as u32
}

/// Do not open or decrypt anyone's archive. Inspect regular directory entries
/// only when a release can migrate a legacy envelope.
pub fn migration_note(root: &Path, version: Version) -> &'static str {
    if version < Version([0, 0, 2, 2]) {
        return "";
    }
    let targets = root.join("targets");
    for dir in [root, &targets] {
        match fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return "",
            _ => return UNKNOWN,
        }
    }
    let Ok(items) = fs::read_dir(targets) else {
        return UNKNOWN;
    };
    for item in items {
        let Ok(item) = item else { return UNKNOWN };
        let name = item.file_name();
        let paged = version >= Version([0, 0, 2, 7]);
        let Some(stem) = name.to_str().and_then(|s| {
            s.strip_suffix(".targets.aux.dpapi")
                .or_else(|| if paged {s.strip_suffix(".targets.aux-v2.dpapi")} else {None})
        })
        else {
            continue;
        };
        if stem.len() != 32 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(m) = item.metadata() else {
            return UNKNOWN;
        };
        if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return UNKNOWN;
        }
        if paged {
            return "\n\nHadal сохранит архив по блокам. Версии до 0.0.2.build.7 не откроют новый формат. Для возможности отката до установки закрой Hadal и скопируй папку профилей целиком.\n";
        }
        return "\n\nПри первом сохранении Hadal перенесёт локальный архив в новый формат. После этого ручной откат на версию старше 0.0.2.build.2 может сделать архив недоступным. Если нужен откат, перед установкой закрой клиент и сделай резервную копию папки профилей.\n";
    }
    ""
}
const UNKNOWN:&str="\n\nНе удалось определить формат локального архива. До установки сохрани резервную копию профилей. После переноса старые версии не смогут открыть новый архив.\n";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn precise_until_the_last_byte() {
        assert_eq!(progress(0, 1), "0,0 из 0,1 МиБ");
        assert_eq!(progress(1, 1), "0,1 из 0,1 МиБ");
        assert_eq!(progress(1048575, 1048576), "0,9 из 1,0 МиБ");
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(1048575, 1048576), 99);
        assert_eq!(percent(u64::MAX, u64::MAX), 100);
        assert_eq!(percent(u64::MAX, 1), 100);
    }
    #[test]
    fn migration_hint_only_for_legacy_data() {
        let root =
            std::env::temp_dir().join(format!("Hadal-migration-hint-{}", std::process::id()));
        let version = Version([0, 0, 2, 3]);
        assert!(!root.exists());
        fs::create_dir(&root).unwrap();
        assert_eq!(migration_note(&root, version), "");
        let folder = root.join("targets");
        fs::create_dir(&folder).unwrap();
        let name = "00000000000000000000000000000000.targets";
        fs::write(folder.join(format!("{name}.aux-v2.dpapi")), b"fixture").unwrap();
        assert!(!migration_note(&root,Version([0,0,2,7])).is_empty());
        assert_eq!(migration_note(&root, version), "");
        fs::write(
            folder.join(format!("{name}.aux.dpapi")),
            b"not a real profile",
        )
        .unwrap();
        assert!(!migration_note(&root, version).is_empty());
        assert_eq!(migration_note(&root, Version([0, 0, 2, 1])), "");
        fs::remove_dir_all(&root).unwrap();
    }
}
