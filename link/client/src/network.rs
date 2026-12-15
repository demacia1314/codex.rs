//! One outbound policy per native app process. Never change the parent shell or
//! machine settings. Requests already sent finish on their original connection.
use reqwest::{Client, ClientBuilder, Url};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

// Low bit = system proxy. A new generation forces even an idle, pooled
// connection to be reconsidered after a preference or Android network change.
static ROUTE: AtomicUsize = AtomicUsize::new(1);

pub fn system_proxy() -> bool {
    ROUTE.load(Ordering::Acquire) & 1 == 1
}

pub fn set_system_proxy(enabled: bool) {
    let _ = ROUTE.try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
        ((old & 1 == 1) != enabled).then(|| old.wrapping_add(1))
    });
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
    ROUTE.fetch_add(2, Ordering::AcqRel);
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
    if system_proxy() {
        system_builder()
    } else {
        Client::builder().no_proxy()
    }
}

fn local(url: &str) -> bool {
    Url::parse(url).ok().is_some_and(|url| {
        url.host_str().is_some_and(|host| {
            let host = host.trim_matches(['[', ']']).trim_end_matches('.');
            host.eq_ignore_ascii_case("localhost")
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.to_canonical().is_loopback())
        })
    })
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
        let preference = ROUTE.load(Ordering::Acquire);
        if preference & 1 == 0 || local(url) {
            return Ok(self.direct.clone());
        }
        let route = SystemRoute {
            preference,
            #[cfg(windows)]
            proxy: windows_proxy(),
        };
        let mut cached = self.system.lock().unwrap();
        if let Some((version, client)) = &*cached
            && *version == route
        {
            return Ok(client.clone());
        }
        let client = (self.configure)(system_builder()).build()?;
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
