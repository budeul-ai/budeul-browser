//! The built-in strict list: hosts of payment windows and internet banking on which every
//! click on a button, link or menu item, every Enter and every accepted dialog needs approval
//! (design §7.2, rule 2). A host is here only with the provider's own page that shows it; the
//! address is in `source`; a host believed to serve such pages but not found in a page of its
//! provider is left out. Checked on 2026-12-04.

/// One host of the built-in list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listed {
    /// Lower case ASCII; it covers its subdomains.
    pub host: &'static str,
    /// Whose host it is and what it serves.
    pub what: &'static str,
    /// The provider's page that shows the host.
    pub source: &'static str,
}

const fn listed(host: &'static str, what: &'static str, source: &'static str) -> Listed {
    Listed { host, what, source }
}

const INICIS: &str = "https://manual.inicis.com/pay/stdpay_pc.html";
const KCP: &str = "https://developer.kcp.co.kr/guide/payment";
const KCP_CONFIG: &str = "https://developer.kcp.co.kr/guide/config";
const NICEPAY: &str = "https://nicepayments.github.io/nicepay-manual/common/preparations.html";
const STRIPE_SECURITY: &str = "https://docs.stripe.com/security/guide";
const PAYPAL: &str =
    "https://developer.paypal.com/docs/archive/express-checkout/ec-initiate-payment/";
const SQUARE: &str =
    "https://developer.squareup.com/reference/square/checkout-api/create-payment-link";

/// The built-in strict list.
pub const BUILT_IN: &[Listed] = &[
    // Korean payment gateways: the payment window, and its test hosts (a test window is still
    // a payment window).
    listed("stdpay.inicis.com", "KG Inicis payment window (PC)", INICIS),
    listed(
        "mobile.inicis.com",
        "KG Inicis payment window (mobile)",
        INICIS,
    ),
    listed(
        "stgstdpay.inicis.com",
        "KG Inicis staging payment window (PC)",
        INICIS,
    ),
    listed(
        "stgmobile.inicis.com",
        "KG Inicis staging payment window (mobile)",
        INICIS,
    ),
    listed("spay.kcp.co.kr", "NHN KCP payment window", KCP),
    listed("testspay.kcp.co.kr", "NHN KCP test payment window", KCP),
    listed(
        "smpay.kcp.co.kr",
        "NHN KCP mobile payment window",
        KCP_CONFIG,
    ),
    listed(
        "testsmpay.kcp.co.kr",
        "NHN KCP test mobile payment window",
        KCP,
    ),
    listed("pay.nicepay.co.kr", "NICE Payments payment window", NICEPAY),
    listed(
        "sandbox-pay.nicepay.co.kr",
        "NICE Payments sandbox payment window",
        NICEPAY,
    ),
    // Korean internet banking, as linked from each bank's own home page or help page.
    listed(
        "obank.kbstar.com",
        "KB Kookmin Bank personal banking",
        "https://www.kbstar.com/",
    ),
    listed(
        "obiz.kbstar.com",
        "KB Kookmin Bank business banking",
        "https://www.kbstar.com/",
    ),
    listed(
        "spib.wooribank.com",
        "Woori Bank personal banking",
        "https://www.wooribank.com/",
    ),
    listed(
        "nbi.wooribank.com",
        "Woori Bank business banking",
        "https://www.wooribank.com/",
    ),
    listed(
        "sbiz.wooribank.com",
        "Woori Bank business banking",
        "https://www.wooribank.com/",
    ),
    listed(
        "mybank.ibk.co.kr",
        "IBK personal banking",
        "https://www.ibk.co.kr/",
    ),
    listed(
        "kiup.ibk.co.kr",
        "IBK business banking",
        "https://www.ibk.co.kr/",
    ),
    listed(
        "banking.nonghyup.com",
        "NH Bank internet banking",
        "https://banking.nonghyup.com/faq.html",
    ),
    listed(
        "biz.kebhana.com",
        "Hana Bank business banking",
        "https://www.kebhana.com/",
    ),
    listed(
        "bank.shinhan.com",
        "Shinhan Bank personal banking (the host's own page, titled 신한은행 개인뱅킹)",
        "https://bank.shinhan.com/index.jsp",
    ),
    listed(
        "bizbank.shinhan.com",
        "Shinhan Bank business banking (the host's own page, headed 신한은행 기업인터넷뱅킹)",
        "https://bizbank.shinhan.com/",
    ),
    // Global payment pages.
    listed("checkout.stripe.com", "Stripe Checkout", STRIPE_SECURITY),
    listed(
        "hooks.stripe.com",
        "Stripe 3D Secure and redirect pages",
        STRIPE_SECURITY,
    ),
    listed("checkout.link.com", "Stripe Link wallet", STRIPE_SECURITY),
    listed(
        "buy.stripe.com",
        "Stripe Payment Links",
        "https://docs.stripe.com/payment-links/url-parameters",
    ),
    listed(
        "invoice.stripe.com",
        "Stripe hosted invoice payment page",
        "https://docs.stripe.com/invoicing/hosted-invoice-page",
    ),
    listed("www.paypal.com", "PayPal checkout", PAYPAL),
    listed("www.sandbox.paypal.com", "PayPal sandbox checkout", PAYPAL),
    listed(
        "eu.adyen.link",
        "Adyen hosted checkout",
        "https://docs.adyen.com/standard/integration/hosted-checkout.md",
    ),
    listed(
        "test.adyen.link",
        "Adyen test payment links",
        "https://docs.adyen.com/unified-commerce/pay-by-link/create-payment-links/api.md",
    ),
    listed("checkout.square.site", "Square checkout", SQUARE),
    listed("square.link", "Square checkout links", SQUARE),
    listed(
        "pay.klarna.com",
        "Klarna hosted payment page",
        "https://docs.klarna.com/hosted-payment-page/api-documentation/create-session/",
    ),
    listed(
        "pay.amazon.com",
        "Amazon Pay checkout",
        "https://developer.amazon.com/docs/amazon-pay-api-v2/checkout-session.html",
    ),
];

/// The strict list in use: the built-in hosts and those a setting added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StrictHosts {
    extra: Vec<String>,
}

impl StrictHosts {
    /// Adds hosts that are already normalised.
    pub(crate) fn with_extra(extra: Vec<String>) -> Self {
        StrictHosts { extra }
    }

    pub(crate) fn extra(&self) -> &[String] {
        &self.extra
    }

    /// The entry that covers the host of `origin`, if any.
    pub(crate) fn covering(&self, origin: &str) -> Option<String> {
        let host = crate::host::of_origin(origin)?;
        BUILT_IN
            .iter()
            .map(|listed| listed.host)
            .chain(self.extra.iter().map(String::as_str))
            .find(|entry| crate::host::covers(entry, &host))
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_hosts_are_normalised_unique_and_cited() {
        let mut seen = std::collections::HashSet::new();
        for listed in BUILT_IN {
            assert_eq!(
                crate::host::normalize(listed.host).as_deref(),
                Ok(listed.host),
                "{listed:?}"
            );
            assert!(seen.insert(listed.host), "{} twice", listed.host);
            assert!(listed.source.starts_with("https://"), "{listed:?}");
            assert!(listed.what.len() > 3, "{listed:?}");
        }
    }

    #[test]
    fn the_list_covers_by_host_and_subdomain() {
        let strict = StrictHosts::with_extra(vec!["localhost".to_owned()]);
        let covered = |origin: &str| strict.covering(origin);
        assert_eq!(
            covered("https://stdpay.inicis.com").as_deref(),
            Some("stdpay.inicis.com")
        );
        assert_eq!(
            covered("https://x.STDPAY.inicis.com.:443").as_deref(),
            Some("stdpay.inicis.com")
        );
        assert_eq!(
            covered("http://localhost:18081").as_deref(),
            Some("localhost")
        );
        assert_eq!(covered("https://inicis.com"), None);
        assert_eq!(covered("https://stdpay.inicis.com.evil.example"), None);
        assert_eq!(covered("http://127.0.0.1:18080"), None);
        assert_eq!(covered("null"), None);
    }
}
