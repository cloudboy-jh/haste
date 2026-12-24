use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use std::{env, fs::File, io, path::PathBuf};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    println!("cargo:rerun-if-env-changed=HASTE_DEV_RUNNER");
    let (name, path) = if env::var_os("HASTE_DEV_RUNNER").is_some() {
        let icon = "../../assets/app-icon/dev.ico";
        println!("cargo:rerun-if-changed={icon}");
        ("Haste Dev", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(icon))
    } else {
        ("Haste", windows_icon()?)
    };
    winresource::WindowsResource::new()
        .set("ProductName", name)
        .set("FileDescription", name)
        .set("OriginalFilename", "haste.exe")
        .set_icon_with_id(path.to_str().unwrap(), "1")
        .compile_for("haste")
}

fn windows_icon() -> io::Result<PathBuf> {
    // Use the full-color Windows artwork, independent of the tray and Dock.
    // Rune loads the 32 and 128 px resources directly, so keep those as
    // bitmaps and compress only Explorer's 256.
    let mut icon = IconDir::new(ResourceType::Icon);
    for size in [16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 128, 256] {
        let path = format!("../../assets/app-icon/shell-{size}.png");
        println!("cargo:rerun-if-changed={path}");
        let image = IconImage::read_png(io::BufReader::new(File::open(path)?))?;
        icon.add_entry(if size == 256 {
            IconDirEntry::encode_as_png(&image)?
        } else {
            IconDirEntry::encode_as_bmp(&image)?
        });
    }
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("haste.ico");
    icon.write(File::create(&path)?)?;
    Ok(path)
}
