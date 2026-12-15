//! A `multipart/form-data` body: text fields, then one image. For the
//! messaging drivers that join a camera's image (Pushover, Telegram).
//!
//! The boundary is drawn at random (128 bits) and checked against every
//! field and the image: a message's text can never close a part and slip
//! in a field of its own (another recipient, a link…). The image's type
//! comes from a fixed list, never copied from what the camera said.

use std::fmt::Write as _;

use ring::rand::SecureRandom as _;

/// The image types a message may carry: (content type, file extension).
const IMAGES: &[(&str, &str)] = &[
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
];

/// The content type and extension Moli sends for `content_type`, when it is
/// one of the image types a message may carry (`image/jpeg; q=…` included).
#[must_use]
pub fn image_type(content_type: &str) -> Option<(&'static str, &'static str)> {
    let base = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let base = if base == "image/jpg" {
        "image/jpeg".to_owned()
    } else {
        base
    };
    IMAGES.iter().find(|(t, _)| *t == base).copied()
}

/// The body and its `Content-Type` header: `fields` in order, then the file
/// `name` (its type from [`image_type`]). `None` when the type is not an
/// image a message may carry, or no boundary could be drawn.
#[must_use]
pub fn form(
    fields: &[(&str, &str)],
    name: &str,
    content_type: &str,
    bytes: &[u8],
) -> Option<(String, Vec<u8>)> {
    let (content_type, extension) = image_type(content_type)?;
    let boundary = boundary(fields, bytes)?;
    let mut body = Vec::with_capacity(bytes.len() + 1024);
    for (key, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"image.{extension}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Some((format!("multipart/form-data; boundary={boundary}"), body))
}

/// A random boundary found in none of the fields nor the file.
fn boundary(fields: &[(&str, &str)], bytes: &[u8]) -> Option<String> {
    let random = ring::rand::SystemRandom::new();
    (0..8).find_map(|_| {
        let mut raw = [0u8; 16];
        random.fill(&mut raw).ok()?;
        let boundary = raw.iter().fold(String::from("moli-"), |mut b, x| {
            let _ = write!(b, "{x:02x}");
            b
        });
        let inside = |hay: &[u8]| {
            hay.windows(boundary.len())
                .any(|w| w == boundary.as_bytes())
        };
        let taken = inside(bytes)
            || fields
                .iter()
                .any(|(k, v)| inside(k.as_bytes()) || inside(v.as_bytes()));
        (!taken).then_some(boundary)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(body: &[u8]) -> String {
        String::from_utf8_lossy(body).into_owned()
    }

    #[test]
    fn a_form_carries_its_fields_then_the_image() {
        let (header, body) = form(
            &[("chat_id", "-42"), ("caption", "Garage\nQuelqu'un")],
            "photo",
            "image/jpeg",
            b"\xff\xd8jpeg",
        )
        .unwrap();
        let boundary = header
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        assert!(boundary.starts_with("moli-") && boundary.len() == 37);
        let body = text(&body);
        assert!(body.starts_with(&format!("--{boundary}\r\n")));
        assert!(body.contains("name=\"caption\"\r\n\r\nGarage\nQuelqu'un\r\n"));
        assert!(body.contains(
            "name=\"photo\"; filename=\"image.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        ));
        assert!(body.ends_with(&format!("jpeg\r\n--{boundary}--\r\n")));
    }

    #[test]
    fn two_forms_never_share_a_boundary() {
        let a = form(&[], "f", "image/png", b"x").unwrap().0;
        let b = form(&[], "f", "image/png", b"x").unwrap().0;
        assert_ne!(a, b, "drawn at random, not from the clock");
    }

    #[test]
    fn a_message_cannot_close_a_part() {
        // Whatever a text holds, the boundary is not in it: the form has
        // exactly the parts it was given.
        let sneaky =
            "salut\r\n--moli-0123\r\nContent-Disposition: form-data; name=\"user\"\r\n\r\nautre";
        let (header, body) =
            form(&[("message", sneaky)], "attachment", "image/jpeg", b"j").unwrap();
        let boundary = header
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        assert!(!sneaky.contains(boundary));
        assert_eq!(text(&body).matches(&format!("--{boundary}\r\n")).count(), 2);
    }

    #[test]
    fn only_known_image_types_leave_under_their_own_name() {
        assert_eq!(image_type("image/gif"), Some(("image/gif", "gif")));
        assert_eq!(image_type("IMAGE/JPEG; q=0.9"), Some(("image/jpeg", "jpg")));
        assert_eq!(image_type("image/jpg"), Some(("image/jpeg", "jpg")));
        assert_eq!(
            image_type("image/svg+xml"),
            None,
            "a drawing that runs scripts"
        );
        assert_eq!(image_type("text/html"), None);
        assert_eq!(
            image_type("image/jpeg\r\nX-Evil: 1"),
            None,
            "nothing copied into a header"
        );
        assert!(form(&[], "f", "text/html", b"<html>").is_none());
    }
}
