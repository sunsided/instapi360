//! Client configuration: which cloud environment and how the client identifies
//! itself.

use std::fmt;

/// Cloud environment / region. The base host is region-selected; this user's
/// desktop `startup.ini` reported `current_area=OverSea` →
/// `HOST_OPENAPI_INSTA360=openapi-g.insta360.com`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Region {
    /// Global (`OverSea` in the desktop app): `openapi-g.insta360.com`.
    #[default]
    Global,
    /// Mainland China: `openapi.insta360.com`.
    Cn,
    /// Test environment: `openapi-test.insta360.com`.
    Test,
    /// US (Virginia) cloud media service: account API on `openapi-g`, media on `service-va`.
    Us,
}

impl Region {
    /// Base origin for the **account/app** API (`/account/*`, `/app/*`).
    #[must_use]
    pub fn openapi_base(self) -> &'static str {
        match self {
            // Global and US share the account host; only their media hosts differ.
            Region::Global | Region::Us => "https://openapi-g.insta360.com",
            Region::Cn => "https://openapi.insta360.com",
            Region::Test => "https://openapi-test.insta360.com",
        }
    }

    /// Base origin for the **cloud media** API (`/cloud/service/*`). This is a
    /// different host from the account API — verified: list/download 404 on
    /// openapi-g but serve from the regional `service-*` host.
    #[must_use]
    pub fn cloud_base(self) -> &'static str {
        match self {
            // "fra" = Frankfurt (OverSea/EU). Other regions' hosts differ; this
            // is the confirmed Global one.
            Region::Global => "https://service-fra.insta360.com",
            Region::Cn => "https://service.insta360.com",
            Region::Test => "https://service-test.insta360.com",
            Region::Us => "https://service-va.insta360.com",
        }
    }

    /// Value sent in the `X-MainLand` header (`1` for CN, `0` otherwise).
    #[must_use]
    pub fn mainland_flag(self) -> &'static str {
        match self {
            Region::Cn => "1",
            _ => "0",
        }
    }
}

/// The platform value sent in `x-insta360-platform` and used to pick the
/// client-identity constants. The desktop app sends `windows`; a future Android
/// build sends `android`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// The Insta360 Studio desktop app on Windows. All captured requests use this value.
    Windows,
    /// The Android app. The API values for this platform are not confirmed.
    Android,
}

impl Platform {
    /// Value for `x-insta360-platform`. The desktop app sends `pc/windows`
    /// (verbatim from captured requests), not just `windows`.
    #[must_use]
    pub fn header_value(self) -> &'static str {
        match self {
            Platform::Windows => "pc/windows",
            Platform::Android => "android",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.header_value())
    }
}

/// Static client identity sent with every API request.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// The cloud environment. It selects the API hosts and the `X-MainLand` flag.
    pub region: Region,
    /// The client platform. It sets the `x-insta360-platform` header.
    pub platform: Platform,
    /// `app_version` header — e.g. the Studio build `6.0.2`.
    pub app_version: String,
    /// `app_traffic` header — release channel (e.g. `release`).
    pub app_traffic: String,
    /// Per-install `X-Equipment-Code`. Persisted by the caller across runs.
    pub equipment_code: String,
    /// UI language sent as `X-Language` (e.g. `en`).
    pub language: String,
    /// `User-Agent` header.
    pub user_agent: String,
}

impl ClientConfig {
    /// Config for the desktop (`windows`) client. The caller fills in
    /// `equipment_code`.
    #[must_use]
    pub fn windows(region: Region) -> Self {
        ClientConfig {
            region,
            platform: Platform::Windows,
            app_version: "6.0.2".to_string(),
            app_traffic: "release".to_string(),
            equipment_code: String::new(),
            language: "en".to_string(),
            user_agent: "insta360/studio".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_region_hosts() {
        assert_eq!(Region::Us.cloud_base(), "https://service-va.insta360.com");
        assert_eq!(Region::Us.openapi_base(), Region::Global.openapi_base());
        assert_eq!(Region::Us.mainland_flag(), "0");
    }

    #[test]
    fn region_hosts_and_flags() {
        assert_eq!(Region::default(), Region::Global);
        assert_eq!(Region::Cn.openapi_base(), "https://openapi.insta360.com");
        assert_eq!(Region::Cn.mainland_flag(), "1");
        assert_eq!(Region::Global.mainland_flag(), "0");
        assert_eq!(
            Region::Test.cloud_base(),
            "https://service-test.insta360.com"
        );
    }

    #[test]
    fn platform_and_config() {
        assert_eq!(Platform::Windows.to_string(), "pc/windows");
        assert_eq!(Platform::Android.header_value(), "android");
        let c = ClientConfig::windows(Region::Us);
        assert_eq!((c.region, c.platform), (Region::Us, Platform::Windows));
    }

    #[test]
    fn all_hosts_are_insta360_https() {
        for r in [Region::Global, Region::Cn, Region::Test, Region::Us] {
            for u in [r.openapi_base(), r.cloud_base()] {
                assert!(
                    u.starts_with("https://") && u.ends_with(".insta360.com"),
                    "{u}"
                );
            }
        }
    }
}
