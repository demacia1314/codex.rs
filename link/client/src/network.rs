//! One outbound policy per native app process. Never change the parent shell or
//! machine settings. Requests already sent finish on their original connection.
use reqwest::{Client, ClientBuilder, Url};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

// Only validated proxy origins can cross the native/worker boundary.
// Never accept userinfo, a path or URL parameters in a proxy setting.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Endpoint(String);

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum Route {
    #[default]
    System,
    Direct,
    Custom(Endpoint),
}

impl Route {
    pub fn system(enabled: bool) -> Self {
        if enabled { Self::System } else { Self::Direct }
    }
    pub fn custom(input: &str) -> Option<Self> {
        let raw = input.trim();
        if raw.len() > 320
            || !raw.is_ascii()
            || raw
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return None;
        }
        let plain = raw.strip_suffix('/').unwrap_or(raw);
        let authority = if plain
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        {
            &plain[7..]
        } else {
            plain
        };
        let (host, port) = authority.rsplit_once(':')?;
        if host.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.len() > 5
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        {
            return None;
        }
        let port = port.parse::<u16>().ok().filter(|p| *p > 0)?;
        let url = Url::parse(&format!("http://{host}:{port}")).ok()?;
        let normalized = url.host_str()?;
        // Reject ambiguous decimal/octal/hex IPv4 abbreviations, which the
        // Android and Rust URL parsers can interpret differently.
        if !host.starts_with('[')
            && (!host.eq_ignore_ascii_case(normalized)
                || host.len() > 253
                || host.split('.').any(|s| {
                    s.is_empty() || s.len() > 63 || s.starts_with('-') || s.ends_with('-')
                }))
        {
            return None;
        }
        Some(Self::Custom(Endpoint(format!(
            "http://{normalized}:{port}"
        ))))
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "direct" => Some(Self::Direct),
            "system" => Some(Self::System),
            url => Self::custom(url),
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            Self::System => "system",
            Self::Direct => "direct",
            Self::Custom(address) => &address.0,
        }
    }
    pub fn is_system(&self) -> bool {
        matches!(self, Self::System)
    }
    fn builder(&self) -> ClientBuilder {
        match self {
            Self::System => system_builder(),
            Self::Direct => Client::builder().no_proxy(),
            Self::Custom(endpoint) => {
                let address = Url::parse(&endpoint.0).expect("validated proxy origin");
                let proxy =
                    reqwest::Proxy::custom(move |url| (!local_url(url)).then(|| address.clone()));
                Client::builder().no_proxy().proxy(proxy)
            }
        }
    }
}

static ROUTE: Mutex<Route> = Mutex::new(Route::System);
static GENERATION: AtomicUsize = AtomicUsize::new(0);

pub fn route() -> Route {
    ROUTE.lock().unwrap().clone()
}

pub fn set_route(next: Route) {
    let mut current = ROUTE.lock().unwrap();
    if *current != next {
        *current = next;
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(target_os = "android")]
static ANDROID_PROXY: Mutex<Option<reqwest::Proxy>> = Mutex::new(None);

#[cfg(target_os = "android")]
pub fn install_android_selector(select: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
    let proxy = reqwest::Proxy::custom(move |url| select(&url.origin().ascii_serialization()));
    *ANDROID_PROXY.lock().unwrap() = Some(proxy);
    network_changed();
}

#[cfg(target_os = "android")]
pub fn network_changed() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

fn system_builder() -> ClientBuilder {
    #[cfg(target_os = "android")]
    {
        // Rust's environment proxy lookup cannot read Android's system selector.
        let direct = Client::builder().no_proxy();
        match ANDROID_PROXY.lock().unwrap().clone() {
            Some(proxy) => direct.proxy(proxy),
            None => direct,
        }
    }
    #[cfg(not(target_os = "android"))]
    Client::builder()
}

/// Short-lived jobs (updates and token refresh) take one route per job.
pub fn builder() -> ClientBuilder {
    route().builder()
}

fn local_url(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        let host = host.trim_matches(['[', ']']).trim_end_matches('.');
        host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.to_canonical().is_loopback())
    })
}

fn local(url: &str) -> bool {
    Url::parse(url).ok().is_some_and(|url| local_url(&url))
}

// reqwest reads the Windows proxy once when a Client is built. Match the
// same three values when reusing that client. This runs on the networking
// thread, never on a timer, the UI thread or a direct/loopback connection.
#[derive(PartialEq)]
struct SystemRoute {
    preference: usize,
    #[cfg(windows)]
    proxy: Option<(String, String)>,
}

#[cfg(windows)]
fn windows_proxy() -> Option<(String, String)> {
    let settings = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if settings.get_u32("ProxyEnable").unwrap_or(0) == 0 {
        return None;
    }
    Some((
        settings.get_string("ProxyServer").unwrap_or_default(),
        settings.get_string("ProxyOverride").unwrap_or_default(),
    ))
}

/// Long-lived clients reuse their pools, selecting the route for every new
/// operation. Client clones are cheap and no lock spans an await.
#[derive(Clone)]
pub struct Clients {
    configure: fn(ClientBuilder) -> ClientBuilder,
    direct: Client,
    system: Arc<Mutex<Option<(SystemRoute, Client)>>>,
}

impl Clients {
    pub fn new(configure: fn(ClientBuilder) -> ClientBuilder) -> reqwest::Result<Self> {
        Ok(Self {
            configure,
            direct: configure(Client::builder().no_proxy()).build()?,
            system: Arc::default(),
        })
    }

    pub fn for_url(&self, url: &str) -> reqwest::Result<Client> {
        let preference = GENERATION.load(Ordering::Acquire);
        let current = route();
        if current == Route::Direct || local(url) {
            return Ok(self.direct.clone());
        }
        let route = SystemRoute {
            preference,
            #[cfg(windows)]
            proxy: if current.is_system() {
                windows_proxy()
            } else {
                None
            },
        };
        let mut cached = self.system.lock().unwrap();
        if let Some((version, client)) = &*cached
            && *version == route
        {
            return Ok(client.clone());
        }
        let client = (self.configure)(current.builder()).build()?;
        *cached = Some((route, client.clone()));
        Ok(client)
    }
}

#[cfg(test)]
#[path = "network_test.rs"]
mod routing;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_endpoint_is_one_explicit_http_authority() {
        for (raw, normalized) in [
            (" 127.0.0.1:7890 ", "http://127.0.0.1:7890"),
            ("http://Proxy.LAN:80/", "http://proxy.lan:80"),
            ("HTTP://[::1]:3128", "http://[::1]:3128"),
        ] {
            let route = Route::custom(raw).unwrap();
            assert_eq!(route.as_str(), normalized);
            assert_eq!(Route::parse(normalized), Some(route));
        }
        for raw in [
            "system",
            "direct",
            "",
            "proxy",
            "user@pc:80",
            "a:b@host:80",
            "http://:80",
            "localhost:0",
            "http://host/path:7890",
            "http://pc:8080?key=x",
            "socks5://localhost:1080",
            "file://host:80",
            "host:80\nX:80",
            "host:65536",
            "pc:80#",
            "localhost..example:80",
            "0127.0.0.1:80",
            "0x7f000001:80",
            "127.1:80",
            "http://pc:abc",
            "::1:80",
            "host:-1",
        ] {
            assert!(Route::custom(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn bypass_is_limited_to_actual_loopback() {
        for url in [
            "http://127.1:8000",
            "http://127.5.6.7",
            "http://[::1]",
            "http://[::ffff:127.0.0.1]",
            "http://LOCALHOST.:81",
        ] {
            assert!(local(url), "{url}");
        }
        for url in [
            "https://localhost.example",
            "http://127.0.0.1.example",
            "https://localhost@proxy.example",
            "https://[2001:db8::1]",
            "https://192.0.2.5",
        ] {
            assert!(!local(url), "{url}");
        }
    }
}
