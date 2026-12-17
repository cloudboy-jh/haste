use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use std::{env, fs::File, io, path::PathBuf};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    // Share the optically scaled tray frames. Rune loads the 32 and 128 px
    // resources directly, so keep those as bitmaps and compress only Explorer's 256.
    let mut icon = IconDir::new(ResourceType::Icon);
    for size in [16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 128, 256] {
        let stem = if size <= 64 { "shell" } else { "icon" };
        let path = format!("../../assets/app-icon/{stem}-{size}.png");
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

    winresource::WindowsResource::new()
        .set("ProductName", "Haste")
        .set("FileDescription", "Haste")
        .set("OriginalFilename", "haste.exe")
        .set_icon_with_id(path.to_str().unwrap(), "1")
        .compile_for("haste")
}
