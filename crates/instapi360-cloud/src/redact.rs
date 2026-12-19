//! Redaction of URLs in text that can reach logs, errors or terminals.

/// Replace every `http://` or `https://` URL in `s` with `<url>`, so signed
/// query strings never reach logs or terminals.
pub(crate) fn redact_urls(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        let at = [rest.find("https://"), rest.find("http://")]
            .into_iter()
            .flatten()
            .min();
        let Some(i) = at else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..i]);
        out.push_str("<url>");
        let tail = &rest[i..];
        let end = tail
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ',' | ')' | ']' | '}')
            })
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_urls_removes_every_url() {
        let s = redact_urls("a https://x/y?Signature=S b \"http://z?k=v\" c");
        assert_eq!(s, "a <url> b \"<url>\" c");
        assert!(!s.contains("Signature"));
        assert_eq!(redact_urls("no urls"), "no urls");
        // JSON-escaped separators do not end a URL, so trailing parameters go too.
        let s = redact_urls(r#"{"u":"https://x/a?S=1\u0026B=2&C=3;D=4"}"#);
        assert_eq!(s, r#"{"u":"<url>"}"#);
    }
}

/// Property tests for [`redact_urls`].
#[cfg(test)]
mod props {
    use proptest::prelude::*;

    use super::redact_urls;

    /// Text with URL pieces mixed in, so that redaction sees many shapes:
    /// bare schemes, complete URLs, and plain text around them.
    fn text_with_urls() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            "[ -~]{0,12}",
            Just("https://".to_owned()),
            Just("http://".to_owned()),
            "https?://[a-z.]{1,8}/[a-zA-Z0-9?&=%/._-]{0,16}",
        ];

        prop::collection::vec(piece, 0..8).prop_map(|parts| parts.concat())
    }

    proptest! {
        /// No `http://` or `https://` URL stays after redaction.
        #[test]
        fn no_url_survives(text in text_with_urls()) {
            let out = redact_urls(&text);
            prop_assert!(!out.contains("http://") && !out.contains("https://"), "{out:?}");
        }

        /// A second redaction changes nothing.
        #[test]
        fn redaction_is_idempotent(text in text_with_urls()) {
            let once = redact_urls(&text);
            prop_assert_eq!(redact_urls(&once), once);
        }

        /// Text without a URL scheme stays unchanged.
        #[test]
        fn plain_text_is_unchanged(text in "[a-zA-Z0-9 ,.;]{0,40}") {
            prop_assert_eq!(redact_urls(&text), text);
        }
    }
}
