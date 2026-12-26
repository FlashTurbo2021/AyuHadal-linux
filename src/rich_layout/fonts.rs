//! Use the same embedded faces for DirectWrite and the native GDI controls.
//! AddFontMemResourceEx fonts are private and absent from the system collection.
use windows::{
    core::{w, IUnknown, Interface, Result, PCWSTR},
    Win32::Graphics::DirectWrite::*,
};

// Same outlines and advances for common scripts, fewer OpenType lookups.
// Keep the full faces for every other script, including mixed paragraphs.
// The Unicode ranges match tools/make-text-fonts.py.
const TEXT: [&[u8]; 2] = [
    include_bytes!("../../fonts/GoogleSans-Text-Regular.ttf"),
    include_bytes!("../../fonts/GoogleSans-Text-SemiBold.ttf"),
];

pub(super) fn compact(text: &str) -> bool {
    text.chars().all(|c| {
        matches!(c as u32,
        0..=0x052f | 0x1c80..=0x27ff | 0x2c60..=0x2c7f |
        0x2de0..=0x2dff | 0xa640..=0xa69f | 0xfe00..=0xfe0f |
        // These supplementary emoji use the Windows fallback in both sets.
        0x1f000..=0x1faff)
    })
}

struct Registration {
    factory: IDWriteFactory,
    loader: IDWriteInMemoryFontFileLoader,
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let _ = self.factory.UnregisterFontFileLoader(&self.loader);
        }
    }
}

struct Embedded {
    family: IDWriteFontCollection,
    text: IDWriteFontCollection,
    system: IDWriteFontCollection,
    _registration: Registration,
}

impl Embedded {
    unsafe fn open(factory: &IDWriteFactory) -> Result<Self> {
        let version = factory.cast::<IDWriteFactory5>()?;
        let loader = version.CreateInMemoryFontFileLoader()?;
        factory.RegisterFontFileLoader(&loader)?;
        let registration = Registration {
            factory: factory.clone(),
            loader,
        };
        let collect = |files: [&'static [u8]; 2]| -> Result<IDWriteFontCollection> {
            let builder = version.CreateFontSetBuilder()?;
            // These bytes are static for the lifetime of the module. An owner
            // prevents DirectWrite making a second heap copy of both TTF files.
            let owner = factory.cast::<IUnknown>()?;
            for (bytes, weight) in files.into_iter().zip([w!("400"), w!("600")]) {
                let file = registration.loader.CreateInMemoryFontFileReference(
                    factory,
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    &owner,
                )?;
                // Use each static face once. Inferring variants from STAT can
                // select simulated bold instead of the embedded semibold file.
                let face =
                    version.CreateFontFaceReference(&file, 0, DWRITE_FONT_SIMULATIONS_NONE)?;
                let prop = |id, value| DWRITE_FONT_PROPERTY {
                    propertyId: id,
                    propertyValue: value,
                    localeName: PCWSTR::null(),
                };
                builder.AddFontFaceReference(
                    &face,
                    &[
                        prop(DWRITE_FONT_PROPERTY_ID_FAMILY_NAME, w!("Hadal Google Sans")),
                        prop(DWRITE_FONT_PROPERTY_ID_WEIGHT, weight),
                        prop(DWRITE_FONT_PROPERTY_ID_STRETCH, w!("5")),
                        prop(DWRITE_FONT_PROPERTY_ID_STYLE, w!("0")),
                    ],
                )?;
            }
            version
                .CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?
                .cast()
        };
        let family = collect(crate::gdi::TEXT_FONTS)?;
        let text = collect(TEXT).unwrap_or_else(|_| family.clone());
        let mut system = None;
        factory.GetSystemFontCollection(&mut system, false)?;
        Ok(Self {
            family,
            text,
            system: system.ok_or_else(windows::core::Error::empty)?,
            _registration: registration,
        })
    }
}

/// Thread-owned and released after the last text layout, before COM teardown.
pub(super) struct Resources {
    pub factory: IDWriteFactory,
    pub fallback: Option<IDWriteFontFallback>,
    embedded: Option<Embedded>,
}

impl Resources {
    pub unsafe fn new() -> Result<Self> {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let fallback = factory
            .cast::<IDWriteFactory2>()
            .and_then(|f| f.GetSystemFontFallback())
            .ok();
        let embedded = Embedded::open(&factory).ok();
        Ok(Self {
            factory,
            fallback,
            embedded,
        })
    }

    pub unsafe fn body(&self, size: f32, compact: bool) -> Result<IDWriteTextFormat> {
        let (family, collection) = match &self.embedded {
            Some(fonts) => (
                w!("Hadal Google Sans"),
                Some(if compact { &fonts.text } else { &fonts.family }),
            ),
            None => (w!("Segoe UI"), None),
        };
        self.factory.CreateTextFormat(
            family,
            collection,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("ru-RU"),
        )
    }

    pub unsafe fn system_run(
        &self,
        layout: &IDWriteTextLayout,
        family: PCWSTR,
        range: DWRITE_TEXT_RANGE,
    ) -> Result<()> {
        if let Some(fonts) = &self.embedded {
            layout.SetFontCollection(&fonts.system, range)?;
        }
        layout.SetFontFamilyName(family, range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_family_has_both_faces_and_keeps_system_runs() {
        unsafe {
            let _apartment = crate::accessibility::Apartment::new();
            let fonts = Resources::new().unwrap();
            let embedded = fonts.embedded.as_ref().expect("private font collection");
            for faces in [&embedded.family, &embedded.text] {
                let mut index = 0;
                let mut exists = Default::default();
                faces
                    .FindFamilyName(w!("Hadal Google Sans"), &mut index, &mut exists)
                    .unwrap();
                assert!(exists.as_bool());
                let family = faces.GetFontFamily(index).unwrap();
                for weight in [DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD] {
                    let font = family
                        .GetFirstMatchingFont(
                            weight,
                            DWRITE_FONT_STRETCH_NORMAL,
                            DWRITE_FONT_STYLE_NORMAL,
                        )
                        .unwrap();
                    assert_eq!(font.GetSimulations(), DWRITE_FONT_SIMULATIONS_NONE);
                    let face = font.CreateFontFace().unwrap();
                    let mut data = std::ptr::null_mut();
                    let mut context = std::ptr::null_mut();
                    let mut size = 0;
                    let mut found = Default::default();
                    face.TryGetFontTable(
                        u32::from_le_bytes(*b"OS/2"),
                        &mut data,
                        &mut size,
                        &mut context,
                        &mut found,
                    )
                    .unwrap();
                    assert!(found.as_bool() && size >= 6 && !data.is_null());
                    let class = data.cast::<u8>().add(4).cast::<u16>().read_unaligned();
                    face.ReleaseFontTable(context);
                    assert_eq!(i32::from(u16::from_be(class)), weight.0);
                }
            }
            assert!(compact("Hadal · Пример Δ 😀"));
            assert!(!compact("Hadal · उदाहरण"));
            assert!(!compact("שלום"));
            let format = fonts.body(16.0, true).unwrap();
            let text: Vec<_> = "Текст 😀".encode_utf16().collect();
            let layout = fonts
                .factory
                .CreateTextLayout(&text, &format, 180.0, 100.0)
                .unwrap();
            fonts
                .system_run(
                    &layout,
                    w!("Segoe UI Emoji"),
                    DWRITE_TEXT_RANGE {
                        startPosition: 6,
                        length: 2,
                    },
                )
                .unwrap();
            for (at, family) in [(0, "Hadal Google Sans"), (6, "Segoe UI Emoji")] {
                let mut name = [0; 48];
                layout.GetFontFamilyName(at, &mut name, None).unwrap();
                let end = name.iter().position(|v| *v == 0).unwrap();
                assert_eq!(String::from_utf16(&name[..end]).unwrap(), family);
            }
        }
    }
}
