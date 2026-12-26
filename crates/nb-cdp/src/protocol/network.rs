//! Request lifecycle and the single-origin latency rule used during a test reload.

use serde::{Deserialize, Serialize};

use super::{Empty, protocol};

/// Turns the request events on. The buffer sizes say how much of the responses the browser
/// keeps for `Network.getResponseBody`; zero keeps nothing.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Enable {
    pub max_total_buffer_size: u32,
    pub max_resource_buffer_size: u32,
    pub max_post_data_size: u32,
}
protocol!(command Enable = "Network.enable" => Empty);

/// Zero rules restores normal timing. The driver derives one literal origin
/// from the tab, never a user-defined pattern or a browser-wide wildcard.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Latency {
    offline: bool,
    matched_network_conditions: Vec<Rule>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Rule {
    url_pattern: String,
    latency: u16,
    download_throughput: i32,
    upload_throughput: i32,
}

impl Latency {
    #[must_use]
    pub fn for_origin(origin: &str, latency: u16) -> Option<Self> {
        let authority = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"))?;
        // No URLPattern metacharacters. A colon is allowed only in a literal
        // IPv6 address or before the numeric port.
        let host = match authority.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
                port.parse::<u16>().ok()?;
                host
            }
            _ => authority,
        };
        let ipv6 = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .is_some_and(|h| h.parse::<std::net::Ipv6Addr>().is_ok());
        if host.is_empty()
            || (!ipv6
                && !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)))
        {
            return None;
        }
        // URLPattern treats a colon as a parameter delimiter, including
        // inside brackets. Keep the scheme and port separators untouched.
        let url_pattern = if ipv6 {
            let literal = host.replace(':', r"\:");
            format!("{}/*", origin.replacen(host, &literal, 1))
        } else {
            format!("{origin}/*")
        };
        Some(Self {
            offline: false,
            matched_network_conditions: vec![Rule {
                url_pattern,
                latency,
                download_throughput: -1,
                upload_throughput: -1,
            }],
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct AppliedRules {
    #[serde(rename = "ruleIds")]
    pub ids: Vec<String>,
}
protocol!(command Latency = "Network.emulateNetworkConditionsByRule" => AppliedRules);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestWillBeSent<'a> {
    /// The same id again when the request was redirected.
    pub request_id: &'a str,
    /// The document that asked; for a navigation, the document being loaded.
    pub loader_id: &'a str,
    pub frame_id: Option<&'a str>,
    /// `Document`, `Stylesheet`, `Image`, `Font`, `Script`, `XHR`, `Fetch` and others.
    #[serde(rename = "type")]
    pub kind: Option<&'a str>,
}
protocol!(event RequestWillBeSent<'a> = "Network.requestWillBeSent");

/// The answer to a request has begun to arrive.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseReceived<'a> {
    /// The document that asked; for a navigation, the document being loaded.
    pub loader_id: &'a str,
    pub frame_id: Option<&'a str>,
    /// `Document` for the answer to a navigation.
    #[serde(rename = "type")]
    pub kind: &'a str,
    #[serde(borrow)]
    pub response: Response<'a>,
}
protocol!(event ResponseReceived<'a> = "Network.responseReceived");

#[derive(Debug, Deserialize)]
pub struct Response<'a> {
    /// The address of the server that answered, an IPv6 address in brackets. Absent when no
    /// server did: an answer from a cache, a `data:` or `blob:` address.
    #[serde(rename = "remoteIPAddress")]
    pub remote_ip_address: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadingFinished<'a> {
    pub request_id: &'a str,
}
protocol!(event LoadingFinished<'a> = "Network.loadingFinished");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadingFailed<'a> {
    pub request_id: &'a str,
    /// For example `net::ERR_EMPTY_RESPONSE`.
    pub error_text: &'a str,
    #[serde(default)]
    pub canceled: bool,
}
protocol!(event LoadingFailed<'a> = "Network.loadingFailed");
