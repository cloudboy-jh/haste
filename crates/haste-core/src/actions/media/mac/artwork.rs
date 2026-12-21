use base64::{engine::general_purpose::STANDARD, Engine};
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::{CFData, CFDataCreateMutable, CFDataRef, CFMutableDataRef};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_foundation_sys::base::CFTypeRef;
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::string::CFStringRef;
use objc2::{msg_send, runtime::AnyObject};
use std::ptr::null;

// Match the entire original string, not a normalized URL that can drop
// credentials, port, dot segments or whitespace.
pub(super) fn spotify_url(url: &str) -> bool {
    url.strip_prefix("https://i.scdn.co/image/")
        .is_some_and(|id| {
            id.len() == 40 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    static kCGImagePropertyPixelWidth: CFStringRef;
    static kCGImagePropertyPixelHeight: CFStringRef;
    static kCGImageSourceCreateThumbnailFromImageAlways: CFStringRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
    static kCGImageDestinationLossyCompressionQuality: CFStringRef;

    fn CGImageSourceCreateWithData(data: CFDataRef, options: CFDictionaryRef) -> CFTypeRef;
    fn CGImageSourceCopyPropertiesAtIndex(
        source: CFTypeRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CFDictionaryRef;
    fn CGImageSourceCreateThumbnailAtIndex(
        source: CFTypeRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CFTypeRef;
    fn CGImageDestinationCreateWithData(
        data: CFMutableDataRef,
        kind: CFStringRef,
        count: usize,
        options: CFDictionaryRef,
    ) -> CFTypeRef;
    fn CGImageDestinationAddImage(dest: CFTypeRef, image: CFTypeRef, properties: CFDictionaryRef);
    fn CGImageDestinationFinalize(dest: CFTypeRef) -> bool;
}

unsafe fn owned(value: CFTypeRef) -> Option<CFType> {
    (!value.is_null()).then(|| CFType::wrap_under_create_rule(value))
}

// The Music descriptor contains the original file. Decode only a bounded
// thumbnail and encode its pixels into a new JPEG, not the source metadata.
pub(super) unsafe fn thumbnail(item: *mut AnyObject) -> Option<String> {
    let data: *mut AnyObject = msg_send![item, data];
    if data.is_null() {
        return None;
    }
    let data = CFData::wrap_under_get_rule(data.cast());
    if !(8..=8 * 1024 * 1024).contains(&data.len()) {
        return None;
    }
    let source = owned(CGImageSourceCreateWithData(
        data.as_concrete_TypeRef(),
        null(),
    ))?;
    let properties = CGImageSourceCopyPropertiesAtIndex(source.as_CFTypeRef(), 0, null());
    if properties.is_null() {
        return None;
    }
    let properties = CFDictionary::<CFString, CFType>::wrap_under_create_rule(properties);
    for key in [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight] {
        let dimension = properties
            .find(CFString::wrap_under_get_rule(key))?
            .downcast::<CFNumber>()?
            .to_i32()?;
        if !(1..=4096).contains(&dimension) {
            return None;
        }
    }
    let options = CFDictionary::from_CFType_pairs(&[
        (
            CFString::wrap_under_get_rule(kCGImageSourceCreateThumbnailFromImageAlways),
            CFBoolean::true_value().into_CFType(),
        ),
        (
            CFString::wrap_under_get_rule(kCGImageSourceCreateThumbnailWithTransform),
            CFBoolean::true_value().into_CFType(),
        ),
        (
            CFString::wrap_under_get_rule(kCGImageSourceThumbnailMaxPixelSize),
            CFNumber::from(192).into_CFType(),
        ),
    ]);
    let image = owned(CGImageSourceCreateThumbnailAtIndex(
        source.as_CFTypeRef(),
        0,
        options.as_concrete_TypeRef(),
    ))?;
    let buffer = CFDataCreateMutable(null(), 0);
    if buffer.is_null() {
        return None;
    }
    let output = CFData::wrap_under_create_rule(buffer);
    let dest = owned(CGImageDestinationCreateWithData(
        buffer,
        CFString::from_static_string("public.jpeg").as_concrete_TypeRef(),
        1,
        null(),
    ))?;
    let quality = CFDictionary::from_CFType_pairs(&[(
        CFString::wrap_under_get_rule(kCGImageDestinationLossyCompressionQuality),
        CFNumber::from(0.78f32),
    )]);
    CGImageDestinationAddImage(
        dest.as_CFTypeRef(),
        image.as_CFTypeRef(),
        quality.as_concrete_TypeRef(),
    );
    if !CGImageDestinationFinalize(dest.as_CFTypeRef()) || !(1..=36 * 1024).contains(&output.len())
    {
        return None;
    }
    Some(STANDARD.encode(output.bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_artwork_requires_a_literal_cdn_image_url() {
        let id = "ab67616d0000b2736b89dbda3a1822ab4d87a0ec";
        let url = format!("https://i.scdn.co/image/{id}");
        assert!(spotify_url(&url));
        for prefix in [
            "http://i.scdn.co/image/",
            "https://i.scdn.co.example/image/",
            "https://i.scdn.co@elsewhere.test/image/",
            "https://me:secret@i.scdn.co/image/",
            "https://i.scdn.co:443/image/",
            "https://i.scdn.co/a/../image/",
            "https://i.scdn.co/image/%2e/",
        ] {
            assert!(!spotify_url(&format!("{prefix}{id}")));
        }
        for suffix in ["/", "?size=500", "#", "\n", "0"] {
            assert!(!spotify_url(&format!("{url}{suffix}")));
        }
        assert!(!spotify_url(&url.replace(id, &id.to_uppercase())));
        assert!(!spotify_url(&url[..url.len() - 1]));
    }
}
