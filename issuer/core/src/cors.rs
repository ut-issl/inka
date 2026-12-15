//! Calls from the application opened directly in a browser.
//!
//! A page may call the issuer only from the one origin the application is
//! served from (`APP_ORIGIN`): its answers carry
//! `Access-Control-Allow-Origin` for that origin and for no other, so a page
//! of another site cannot read them. Nothing is sent with credentials: the
//! issuer sets no cookie, and a login travels in the body.

/// The methods a page may call the issuer with.
pub const ALLOW_METHODS: &str = "GET, POST";

/// The request headers a page may send: the type of its JSON body.
pub const ALLOW_HEADERS: &str = "Content-Type";

/// How long a browser may keep the answer to a preflight, in seconds.
pub const MAX_AGE: &str = "600";

/// The origin to allow for a request from `origin`, when it is the
/// application's, `app_origin`. Compared exactly: a scheme, host and port,
/// as a browser sends them.
#[must_use]
pub fn allowed<'a>(origin: Option<&'a str>, app_origin: Option<&str>) -> Option<&'a str> {
    let app_origin = app_origin.map(str::trim).filter(|o| !o.is_empty())?;
    origin.filter(|origin| *origin == app_origin)
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn only_the_application_origin_is_allowed() {
        let app = Some("https://app.inka-project.org");
        assert_eq!(
            allowed(Some("https://app.inka-project.org"), app),
            Some("https://app.inka-project.org")
        );
        assert_eq!(allowed(Some("https://inka-project.org"), app), None);
        assert_eq!(
            allowed(Some("https://app.inka-project.org.evil"), app),
            None
        );
        assert_eq!(allowed(Some("http://app.inka-project.org"), app), None);
        assert_eq!(allowed(Some("null"), app), None);
        assert_eq!(allowed(None, app), None);
        // No application set up: no origin is allowed.
        assert_eq!(allowed(Some("https://app.inka-project.org"), None), None);
        assert_eq!(allowed(Some(""), Some(" ")), None);
    }
}
