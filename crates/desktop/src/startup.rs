//! Startup can fail before a GUI window exists, including in console-free releases.
#[derive(serde::Deserialize)]
pub(crate) struct AppIdentity {
    #[serde(rename = "productName")]
    pub product_name: &'static str,
    pub identifier: &'static str,
}
pub(crate) fn identity() -> &'static AppIdentity {
    static IDENTITY: std::sync::OnceLock<AppIdentity> = std::sync::OnceLock::new();
    IDENTITY.get_or_init(|| {
        serde_json::from_str(include_str!("../../../packaging/app.json"))
            .expect("Compiled application identity must be valid")
    })
}
pub(crate) fn open_services(
    e2e_root: Option<std::ffi::OsString>,
    app_root: impl FnOnce() -> anyhow::Result<std::path::PathBuf>,
    runtime: tokio::runtime::Handle,
) -> anyhow::Result<(std::path::PathBuf, crate::application::AppState)> {
    #[cfg(feature = "e2e-test")]
    let root = {
        let _ = app_root;
        let root = std::path::PathBuf::from(e2e_root.ok_or_else(|| {
            anyhow::anyhow!("E2E startup requires an explicit absolute SURTITLE_E2E_DATA_DIR")
        })?);
        anyhow::ensure!(
            root.is_absolute(),
            "E2E startup requires an explicit absolute SURTITLE_E2E_DATA_DIR"
        );
        root
    };
    #[cfg(not(feature = "e2e-test"))]
    let root = {
        let _ = e2e_root;
        app_root()?
    };
    let services = crate::application::Services::open_with_runtime(root.clone(), runtime).map_err(
        |error| {
            anyhow::anyhow!(
                "Could not open Surtitle data at {}:\n{error:#}",
                root.display()
            )
        },
    )?;
    #[cfg(feature = "e2e-test")]
    crate::application::ai::fixtures::configure_mock_from_environment(&services)?;
    Ok((root, services))
}

pub fn report_startup_failure(error: impl std::fmt::Display) -> ! {
    // Keep a locked or damaged profile actionable without resetting or deleting
    // the user's data as an error recovery step.
    eprintln!("Could not start Surtitle: {error}");
    rfd::MessageDialog::new()
        .set_title(identity().product_name)
        .set_level(rfd::MessageLevel::Error)
        .set_description(format!(
            "Surtitle を起動できませんでした / Surtitle could not start\n\n{error}\n\n\
             別の Surtitle が動作中の場合は、そのウィンドウを閉じて再試行してください。\n\
             データを開けない場合は、上記の場所へのアクセス権と空き容量を確認してください。\n\n\
             Close any other Surtitle window and try again. If the data cannot be opened, \
             check access to the location above and available disk space."
        ))
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "e2e-test")]
    fn e2e_startup_without_an_absolute_test_root_never_opens_the_normal_profile() {
        let temporary = tempfile::tempdir().unwrap();
        for isolated in [None, Some("".into()), Some("relative-e2e-profile".into())] {
            let normal = temporary.path().join("normal-profile");
            let mut default_requested = false;
            let result = open_services(
                isolated,
                || {
                    default_requested = true;
                    Ok(normal.clone())
                },
                crate::runtime::test_runtime(),
            );
            assert!(
                result.is_err(),
                "An E2E build requires an absolute test profile"
            );
            assert!(
                !default_requested,
                "Do not resolve the installed profile for an E2E build"
            );
            assert!(
                !normal.exists(),
                "Rejected startup must not create a normal profile"
            );
        }
    }

    #[test]
    #[cfg(feature = "e2e-test")]
    fn e2e_startup_opens_only_the_explicit_absolute_test_profile() {
        let temporary = tempfile::tempdir().unwrap();
        let isolated = temporary.path().join("isolated-profile");
        std::fs::create_dir_all(&isolated).unwrap();
        for filename in ["learning.sqlite", "workspace.sqlite", "charges.sqlite"] {
            std::fs::write(isolated.join(filename), b"original profile database").unwrap();
        }
        let (root, _state) = open_services(
            Some(isolated.clone().into_os_string()),
            || panic!("E2E startup must not consult the installed profile"),
            crate::runtime::test_runtime(),
        )
        .unwrap();
        assert_eq!(root, isolated);
        for (filename, expected_version) in [("learning", 2), ("workspace", 1), ("vertex-usage", 2)]
        {
            let db =
                rusqlite::Connection::open(isolated.join(format!("data-v1/{filename}.sqlite")))
                    .unwrap();
            let version: u32 = db
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap();
            assert_eq!(version, expected_version);
        }
        for filename in ["learning.sqlite", "workspace.sqlite", "charges.sqlite"] {
            assert_eq!(
                std::fs::read(isolated.join(filename)).unwrap(),
                b"original profile database"
            );
        }
    }

    #[test]
    fn startup_preserves_unsupported_learning_databases() {
        for version in [0, 1, 3] {
            let temporary = tempfile::tempdir().unwrap();
            let directory = temporary.path().join("data-v1");
            std::fs::create_dir(&directory).unwrap();
            let path = directory.join("learning.sqlite");
            let previous = rusqlite::Connection::open(&path).unwrap();
            previous
                .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE cards(id TEXT PRIMARY KEY, data TEXT NOT NULL); INSERT INTO cards VALUES('original','saved development data');")
                .unwrap();
            previous
                .pragma_update(None, "user_version", version)
                .unwrap();
            drop(previous);
            let before = std::fs::read(&path).unwrap();

            let error = crate::application::Services::open(temporary.path().to_owned())
                .err()
                .expect("Unsupported learning data must prevent startup");
            assert!(format!("{error:#}").contains("Unsupported learning database version"));
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    #[cfg(not(feature = "e2e-test"))]
    fn ordinary_startup_ignores_the_test_profile_override() {
        let temporary = tempfile::tempdir().unwrap();
        let normal = temporary.path().join("normal-profile");
        let isolated = temporary.path().join("ignored-test-profile");
        let (root, _state) = open_services(
            Some(isolated.clone().into_os_string()),
            || Ok(normal.clone()),
            crate::runtime::test_runtime(),
        )
        .unwrap();
        assert_eq!(root, normal);
        assert!(!isolated.exists());
    }

    fn svg_brand_rgb(svg: &str) -> (u8, u8, u8) {
        let rect = svg
            .split("<rect")
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .expect("public/surtitle.svg must contain a background <rect>");
        let hex = rect
            .split("fill=\"#")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("public/surtitle.svg background <rect> must declare a hex fill");
        assert_eq!(hex.len(), 6, "Expected 6-digit hex brand fill, got #{hex}");
        (
            u8::from_str_radix(&hex[0..2], 16).unwrap(),
            u8::from_str_radix(&hex[2..4], 16).unwrap(),
            u8::from_str_radix(&hex[4..6], 16).unwrap(),
        )
    }

    #[test]
    fn windows_icon_matches_svg_brand_and_resource_contract() {
        let rc = include_str!("../../../packaging/surtitle.rc");
        let active_lines: Vec<_> = rc
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .collect();
        assert_eq!(
            active_lines,
            [r#"1 ICON "surtitle.ico""#, r#"1 24 "surtitle.manifest""#],
            "Windows must load the application icon and RT_MANIFEST at resource ID 1"
        );
        let manifest = include_str!("../../../packaging/surtitle.manifest");
        assert!(manifest.contains(">PerMonitorV2</dpiAwareness>"));
        assert!(manifest.contains(r#"name="Microsoft.Windows.Common-Controls""#));

        let (brand_r, brand_g, brand_b) =
            svg_brand_rgb(include_str!("../../../public/surtitle.svg"));
        let ico = include_bytes!("../../../packaging/surtitle.ico");
        assert!(ico.len() >= 6, "ICO header is truncated");
        assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0);
        assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1);
        let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
        assert_eq!(count, 6);
        assert!(ico.len() >= 6 + count * 16);

        let mut dims = Vec::with_capacity(count);
        for index in 0..count {
            let entry = &ico[6 + index * 16..6 + (index + 1) * 16];
            let width = if entry[0] == 0 {
                256usize
            } else {
                usize::from(entry[0])
            };
            let height = if entry[1] == 0 {
                256usize
            } else {
                usize::from(entry[1])
            };
            assert_eq!(width, height, "Icon frame must be square");
            assert_eq!(u16::from_le_bytes([entry[4], entry[5]]), 1);
            assert_eq!(u16::from_le_bytes([entry[6], entry[7]]), 32);
            let byte_len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
            let payload = ico
                .get(offset..offset + byte_len)
                .expect("ICO entry payload must stay within file bounds");
            dims.push(width);

            if width == 256 {
                assert!(payload.starts_with(b"\x89PNG\r\n\x1a\n"));
                let png_w =
                    u32::from_be_bytes([payload[16], payload[17], payload[18], payload[19]]);
                let png_h =
                    u32::from_be_bytes([payload[20], payload[21], payload[22], payload[23]]);
                assert_eq!((png_w, png_h), (256, 256));
            } else {
                assert!(payload.len() >= 40);
                let header_size =
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let bmp_w = i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let bmp_h = i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                let bpp = u16::from_le_bytes([payload[14], payload[15]]);
                let compression =
                    u32::from_le_bytes([payload[16], payload[17], payload[18], payload[19]]);
                assert_eq!(header_size, 40);
                assert_eq!(bmp_w, width as i32);
                assert_eq!(bmp_h, (height * 2) as i32);
                assert_eq!(bpp, 32);
                assert_eq!(compression, 0);

                let pixel = |x: usize, y: usize| -> (u8, u8, u8, u8) {
                    let row = height - 1 - y;
                    let start = 40 + (row * width + x) * 4;
                    (
                        payload[start + 2],
                        payload[start + 1],
                        payload[start],
                        payload[start + 3],
                    )
                };
                assert_eq!(
                    pixel(0, 0).3,
                    0,
                    "{width}x{height} corner must be transparent"
                );
                assert_eq!(
                    pixel(width / 2, (height / 8).max(1)),
                    (brand_r, brand_g, brand_b, 255),
                    "{width}x{height} background must match public/surtitle.svg"
                );
                assert_eq!(
                    pixel(width / 2, height / 2),
                    (255, 255, 255, 255),
                    "{width}x{height} center glyph must be white"
                );
            }
        }
        assert_eq!(dims, [16, 24, 32, 48, 64, 256]);
    }
}
