//! The `Network` domain, only to know which requests are in flight and which server answered
//! the request of a document.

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
