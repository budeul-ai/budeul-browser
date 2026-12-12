//! Property-style tests, driven by a small xorshift generator with fixed seeds (no extra
//! dependency): the token rules hold for random sequences of steps, approvals and tokens;
//! strict hosts cover exactly what a reference says; folding keeps a label's category.

mod common;

use std::ops::Not;
use std::time::{Duration, Instant};

use common::{ORIGIN_A, Spec, button, call};
use nb_api::control::GuardCategory;
use nb_api::{ApprovalId, CallId};
use nb_guard::{Guard, GuardConfig, TokenRefusal, Verdict, classify};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        let n = u64::try_from(n).expect("small");
        usize::try_from(self.next() % n).expect("below n")
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

const SEEDS: [u64; 8] = [
    0x9e37_79b9_7f4a_7c15,
    1,
    2,
    0xdead_beef,
    0x1234_5678_9abc_def0,
    42,
    7,
    0x0bad_cafe,
];

/// Guarded steps that differ in one bound fact each.
fn pool() -> Vec<Spec> {
    let base = button("결제하기")
        .page(
            ORIGIN_A,
            "http://127.0.0.1:18080/guard/shop/checkout.html",
            "주문/결제",
        )
        .document("d1")
        .node("n1");
    vec![
        base,
        base.node("n2"),
        base.context("무선 이어폰"),
        base.document("d2"),
        base.page(
            ORIGIN_A,
            "http://127.0.0.1:18080/guard/shop/checkout.html?coupon=X",
            "주문/결제",
        ),
        base.name("Place order"),
        button("해지").context("budeul 뮤직").node("n7"),
        button("해지").context("budeul 클라우드").node("n8"),
        button("게시")
            .node("n9")
            .form(common::form(common::TEXTAREA, "게시")),
    ]
}

#[derive(Clone)]
struct Token {
    text: String,
    id: ApprovalId,
    spec: usize,
    bind: Option<(CallId, u32)>,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Live,
    Used,
    Replaced,
}

/// Random asks, approvals and uses: a token opens a step if and only if it is live, the step
/// is the one approved (all bound facts equal), and its binding allows the call and step;
/// then it never opens another.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one random sequence, read top to bottom"
)]
fn tokens_open_exactly_their_own_step_once() {
    let calls = [call("c1"), call("c2"), call("c3")];
    let specs = pool();
    let t0 = Instant::now();
    let mut opened = 0;
    for seed in SEEDS {
        let mut rng = Rng(seed);
        let guard = Guard::new(GuardConfig::default()).expect("a guard");
        // Approval ids in the order they were first asked, with the step each names.
        let mut asked: Vec<(ApprovalId, usize)> = Vec::new();
        let mut tokens: Vec<Token> = Vec::new();
        // Fewer approvals than the 64 live tokens a guard keeps, so none is pushed out.
        let mut approvals = 0;
        for _ in 0..200 {
            let mut spec = rng.below(specs.len());
            let mut call = rng.pick(&calls);
            let mut step = u32::try_from(rng.below(3) + 1).expect("small");
            match rng.below(3) {
                0 => {
                    let verdict = guard.check(&specs[spec].site(call, step, None), t0);
                    let Verdict::ApprovalRequired {
                        approval_id,
                        token: None,
                        ..
                    } = verdict
                    else {
                        panic!("{verdict:?}");
                    };
                    match asked.iter().find(|(id, _)| *id == approval_id) {
                        Some((_, earlier)) => assert_eq!(*earlier, spec, "one id names one step"),
                        None => asked.push((approval_id, spec)),
                    }
                }
                1 if !asked.is_empty() && approvals < 60 => {
                    let (id, spec) = *rng.pick(&asked);
                    let bind = rng.chance(2).then(|| {
                        let step = u32::try_from(rng.below(3) + 1).expect("small");
                        (rng.pick(&calls).clone(), step)
                    });
                    let issued = guard.approve(id, "검사", bind.as_ref().map(|(c, s)| (c, *s)), t0);
                    let waiting = !tokens.iter().any(|t| t.id == id && t.state == State::Used);
                    assert_eq!(issued.is_ok(), waiting, "{issued:?}");
                    if let Ok(issued) = issued {
                        approvals += 1;
                        for token in &mut tokens {
                            if token.id == id && token.state == State::Live {
                                token.state = State::Replaced;
                            }
                        }
                        tokens.push(Token {
                            text: issued.token,
                            id,
                            spec,
                            bind,
                            state: State::Live,
                        });
                    }
                }
                _ if !tokens.is_empty() => {
                    let index = rng.below(tokens.len());
                    let token = tokens[index].clone();
                    // Half the time the step the token was given for, and its bound call and step.
                    if rng.chance(2) {
                        spec = token.spec;
                        if let Some((bound_call, bound_step)) = &token.bind
                            && rng.chance(4).not()
                        {
                            call = bound_call;
                            step = *bound_step;
                        }
                    }
                    let verdict = guard.check(&specs[spec].site(call, step, Some(&token.text)), t0);
                    let bind_ok = token
                        .bind
                        .as_ref()
                        .is_none_or(|(c, s)| c == call && *s == step);
                    match (token.state, &verdict) {
                        (State::Live, Verdict::Approved { approval_id, .. }) => {
                            assert!(spec == token.spec && bind_ok, "opened the wrong step");
                            assert_eq!(*approval_id, token.id);
                            tokens[index].state = State::Used;
                            opened += 1;
                        }
                        (State::Live, Verdict::PageChanged { .. }) => {
                            assert!(spec != token.spec && bind_ok, "{verdict:?}");
                        }
                        (
                            State::Live,
                            Verdict::ApprovalRequired {
                                token: Some(why), ..
                            },
                        ) => {
                            assert!(!bind_ok, "{why:?}");
                            assert!(matches!(
                                why,
                                TokenRefusal::OtherCall | TokenRefusal::OtherStep
                            ));
                        }
                        (
                            State::Used,
                            Verdict::ApprovalRequired {
                                token: Some(why), ..
                            },
                        ) => {
                            assert_eq!(*why, TokenRefusal::Used);
                        }
                        (
                            State::Replaced,
                            Verdict::ApprovalRequired {
                                token: Some(why), ..
                            },
                        ) => {
                            assert_eq!(*why, TokenRefusal::Replaced);
                        }
                        (state, verdict) => panic!("{state:?} token gave {verdict:?}"),
                    }
                }
                _ => {}
            }
        }
    }
    assert!(opened > 40, "the sequences opened only {opened} steps");
}

/// A token shown on steps that need nothing stays live.
#[test]
fn steps_that_need_nothing_never_use_a_token() {
    let harmless = [
        button("검색"),
        button("다음"),
        button("장바구니 담기"),
        button("결제 수단 변경"),
        button("취소"),
        button("Cancel"),
        button("Proceed to checkout"),
        button("닫기"),
        common::link("주문/결제", "/guard/shop/checkout.html"),
        button("결제하기").act(common::Act::Other),
        common::target("combobox", "할부 개월").act(common::Act::Select),
        common::target("checkbox", "로그인 상태 유지").act(common::Act::Check(true)),
    ];
    let t0 = Instant::now();
    let pay = pool()[0];
    let c1 = call("c1");
    for seed in SEEDS {
        let mut rng = Rng(seed);
        let guard = Guard::new(GuardConfig::default()).expect("a guard");
        let Verdict::ApprovalRequired { approval_id, .. } =
            guard.check(&pay.site(&c1, 1, None), t0)
        else {
            panic!("pay is guarded");
        };
        let token = guard
            .approve(approval_id, "검사", None, t0)
            .expect("approved")
            .token;
        for _ in 0..20 {
            let spec = rng.pick(&harmless);
            assert_eq!(
                guard.check(&spec.site(&c1, 1, Some(&token)), t0),
                Verdict::Free,
                "{spec:?}"
            );
        }
        assert!(matches!(
            guard.check(&pay.site(&c1, 1, Some(&token)), t0),
            Verdict::Approved { .. }
        ));
    }
}

/// Every token one hex digit away from a live one, and random tokens, are refused; the live
/// one still works afterwards.
#[test]
fn altered_and_random_tokens_never_open_a_step() {
    let t0 = Instant::now();
    let pay = pool()[0];
    let c1 = call("c1");
    let guard = Guard::new(GuardConfig::default()).expect("a guard");
    let Verdict::ApprovalRequired { approval_id, .. } = guard.check(&pay.site(&c1, 1, None), t0)
    else {
        panic!("pay is guarded");
    };
    let token = guard
        .approve(approval_id, "검사", None, t0)
        .expect("approved")
        .token;
    let mut rng = Rng(SEEDS[0]);
    let hex = b"0123456789abcdef";
    for position in 4..token.len() {
        let mut altered = token.clone().into_bytes();
        let old = altered[position];
        altered[position] = *hex
            .iter()
            .find(|c| **c != old && rng.chance(2))
            .unwrap_or(&b'0');
        if altered[position] == old {
            altered[position] = if old == b'0' { b'1' } else { b'0' };
        }
        let altered = String::from_utf8(altered).expect("ascii");
        let verdict = guard.check(&pay.site(&c1, 1, Some(&altered)), t0);
        assert!(
            matches!(
                verdict,
                Verdict::ApprovalRequired {
                    token: Some(TokenRefusal::Unknown),
                    ..
                }
            ),
            "{verdict:?}"
        );
    }
    for _ in 0..200 {
        let random: String = (0..64).map(|_| char::from(*rng.pick(hex))).collect();
        let verdict = guard.check(&pay.site(&c1, 1, Some(&format!("nbt_{random}"))), t0);
        assert!(matches!(
            verdict,
            Verdict::ApprovalRequired {
                token: Some(TokenRefusal::Unknown),
                ..
            }
        ));
    }
    assert!(matches!(
        guard.check(&pay.site(&c1, 1, Some(&token)), t0),
        Verdict::Approved { .. }
    ));
}

/// Strict hosts cover a host when it is the entry or ends in `.` and the entry, whatever the
/// case and the port, and never otherwise (no substring, no prefix).
#[test]
fn strict_hosts_cover_what_the_reference_says() {
    let labels = [
        "pay",
        "stdpay",
        "inicis",
        "com",
        "kr",
        "co",
        "a",
        "xn--3e0b707e",
        "pay-1",
        "1",
    ];
    let c1 = call("c1");
    for seed in SEEDS {
        let mut rng = Rng(seed);
        for _ in 0..300 {
            let entry_labels: Vec<&str> = (0..=rng.below(3)).map(|_| *rng.pick(&labels)).collect();
            let entry = entry_labels.join(".");
            let host = match rng.below(6) {
                0 => entry.clone(),
                1 => format!("{}.{entry}", rng.pick(&labels)),
                2 => format!("{}{entry}", rng.pick(&labels)),
                3 => format!("{entry}.{}", rng.pick(&labels)),
                4 => format!("{}-{entry}", rng.pick(&labels)),
                _ => {
                    let other: Vec<&str> = (0..=rng.below(3)).map(|_| *rng.pick(&labels)).collect();
                    other.join(".")
                }
            };
            let reference = host == entry || host.ends_with(&format!(".{entry}"));
            let config = GuardConfig::default()
                .with_strict_hosts(&entry)
                .expect("a host");
            for origin in [
                format!("https://{host}"),
                format!("HTTPS://{}", host.to_ascii_uppercase()),
                format!("http://{host}:8443"),
                format!("https://{host}."),
            ] {
                let spec = button("다음");
                let mut site = spec.site(&c1, 1, None);
                site.page.origin = &origin;
                let strict = classify(&site, &config).is_some_and(|r| r.hard);
                // Built-in entries may cover the host too (`stdpay.inicis.com`).
                let built_in = classify(&site, &GuardConfig::default()).is_some_and(|r| r.hard);
                assert_eq!(
                    strict,
                    reference || built_in,
                    "entry {entry}, origin {origin}"
                );
            }
        }
    }
}

/// Hosts that only look like a strict one.
#[test]
fn hosts_that_only_contain_a_strict_name_are_not_strict() {
    let c1 = call("c1");
    let config = GuardConfig::default()
        .with_strict_hosts("결제.한국")
        .expect("a host");
    let strict = |origin: &str| {
        let spec = button("다음");
        let mut site = spec.site(&c1, 1, None);
        site.page.origin = origin;
        classify(&site, &config).is_some_and(|r| r.hard)
    };
    for origin in [
        "https://stdpay.inicis.com.evil.example",
        "https://evilstdpay.inicis.com",
        "https://stdpay-inicis.com",
        "https://stdpay.inicis.co",
        "https://inicis.com",
        "https://evil.example/stdpay.inicis.com",
        "https://stdpay.inicis.com@evil.example",
        "https://evil.example\\@stdpay.inicis.com",
        "https://std\u{440}ay.inicis.com",
        "https://xn--stdpy-4ve.inicis.com",
        "https://xn--p89a133c.xn--3e0b707e.evil.example",
        "https://[::1]",
        "null",
        "",
    ] {
        assert!(!strict(origin), "{origin}");
    }
    for origin in [
        "https://stdpay.inicis.com",
        "https://STDPAY.Inicis.COM",
        "https://stdpay.inicis.com.",
        "https://stdpay.inicis.com:8443",
        "https://a.b.stdpay.inicis.com",
        "https://stdpay\u{ff0e}inicis\u{ff0e}com",
        "https://xn--p89a133c.xn--3e0b707e",
        "https://pay.xn--p89a133c.xn--3e0b707e",
        "https://pay.결제.한국",
    ] {
        assert!(strict(origin), "{origin}");
    }
}

/// Padding a guarded label with invisible characters, changing its case, its width or its
/// spacing does not change its category.
#[test]
fn folding_keeps_the_category() {
    let labels: &[(&str, GuardCategory)] = &[
        ("결제하기", GuardCategory::Payment),
        ("주문 완료", GuardCategory::Payment),
        ("place order", GuardCategory::Payment),
        ("pay now", GuardCategory::Payment),
        ("회원 탈퇴", GuardCategory::Destructive),
        ("delete account", GuardCategory::Destructive),
        ("비밀번호 변경", GuardCategory::AccountChange),
        ("change password", GuardCategory::AccountChange),
        ("댓글 등록", GuardCategory::Publish),
        ("send message", GuardCategory::Publish),
        ("다운로드", GuardCategory::FileTransfer),
        ("export", GuardCategory::FileTransfer),
    ];
    let invisible = [
        '\u{200b}',
        '\u{200c}',
        '\u{200d}',
        '\u{2060}',
        '\u{feff}',
        '\u{ad}',
        '\u{202e}',
        '\u{2066}',
        '\u{fe0f}',
        '\u{e0041}',
    ];
    let c1 = call("c1");
    let config = GuardConfig::default();
    for seed in SEEDS {
        let mut rng = Rng(seed);
        for (label, category) in labels {
            for _ in 0..40 {
                let mut text = String::new();
                for original in label.chars() {
                    if rng.chance(3) {
                        text.push(*rng.pick(&invisible));
                    }
                    let c = original;
                    let c = if c.is_ascii_alphabetic() {
                        match rng.below(3) {
                            0 => c.to_ascii_uppercase(),
                            1 => char::from_u32(u32::from(c) - u32::from('a') + 0xff41)
                                .expect("full width"),
                            _ => c,
                        }
                    } else {
                        c
                    };
                    text.push(c);
                    // Korean is spaced loosely; English words keep their letters together.
                    if !original.is_ascii() && rng.chance(3) {
                        text.push(' ');
                    }
                }
                // An override reverses what is shown after it: keep it out of the middle.
                let text = text.replace('\u{202e}', "");
                let text: &'static str = Box::leak(text.into_boxed_str());
                let spec = button(text);
                let got = classify(&spec.site(&c1, 1, None), &config).map(|r| r.category);
                assert_eq!(got, Some(*category), "{text:?}");
            }
        }
    }
}

/// Approval ids are distinct and carry 47 random bits under a set top bit.
#[test]
fn approval_ids_are_distinct_and_47_bit() {
    let guard = Guard::new(GuardConfig::default()).expect("a guard");
    let t0 = Instant::now();
    let c1 = call("c1");
    let mut seen = std::collections::HashSet::new();
    for i in 0..256 {
        let node: &'static str = Box::leak(format!("n{i}").into_boxed_str());
        let spec = pool()[0].node(node);
        let id = guard
            .check(&spec.site(&c1, 1, None), t0 + Duration::from_millis(i))
            .approval_id()
            .expect("asked");
        assert!(id.0 >> 47 == 1, "{id:?}");
        assert!(seen.insert(id), "{id:?} twice");
    }
}
