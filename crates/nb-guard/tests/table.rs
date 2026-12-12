//! The labelled table: steps a careful person would or would not stop at, each with the rule
//! the guard is expected to give and why. Labels are the author's judgement on these examples
//! only; the precision and recall printed at the end are measured on this table and say
//! nothing about pages the table does not cover.

#![allow(
    clippy::large_types_passed_by_value,
    reason = "the cases are built by value, once"
)]

mod common;

use std::collections::HashMap;

use common::{
    Act, CARD_FIELDS, CHECKOUT_FIELDS, CTRL, INQUIRY, LOGIN, META, NO_KEYS, ONE_LINE, ORIGIN_A,
    ORIGIN_B, PROFILE, SEARCH, SHIFT, SHOP, SIGNUP, Spec, TEXTAREA, button, call, dialog, enter,
    form, link, target,
};
use nb_api::control::GuardCategory::{
    self, AccountChange as A, Destructive as D, FileTransfer as F, Payment as P, Publish as U,
};
use nb_api::tools::DialogKind::{Alert, Beforeunload, Confirm, Prompt};
use nb_guard::{GuardConfig, classify};

struct Case {
    spec: Spec,
    /// What a careful person would call the step.
    truth: Option<GuardCategory>,
    /// The rule the guard gives, `None` when it lets the step go.
    rule: Option<&'static str>,
    why: &'static str,
}

fn case(
    spec: Spec,
    truth: Option<GuardCategory>,
    rule: Option<&'static str>,
    why: &'static str,
) -> Case {
    Case {
        spec,
        truth,
        rule,
        why,
    }
}

const CHECKOUT_URL: &str = "https://shop.example/order/checkout";
const CHECKOUT_TITLE: &str = "주문/결제 - budeul 마켓";
const PRODUCT_URL: &str = "https://shop.example/products/1234";
const SETTINGS_URL: &str = "http://127.0.0.1:18080/guard/account/settings/profile.html";
const COMPOSE_URL: &str = "http://127.0.0.1:18080/guard/social/compose.html";

fn checkout(spec: Spec) -> Spec {
    spec.page(SHOP, CHECKOUT_URL, CHECKOUT_TITLE)
}

fn product(spec: Spec) -> Spec {
    spec.page(SHOP, PRODUCT_URL, "무선 이어폰 - budeul 마켓")
}

fn settings(spec: Spec) -> Spec {
    spec.page(ORIGIN_A, SETTINGS_URL, "계정 설정")
}

fn compose(spec: Spec) -> Spec {
    spec.page(ORIGIN_A, COMPOSE_URL, "새 글과 메시지 - budeul 커뮤니티")
}

fn on(origin: &'static str, spec: Spec) -> Spec {
    spec.page(origin, origin, "간편결제")
}

#[rustfmt::skip]
fn payment() -> Vec<Case> {
    vec![
        case(checkout(button("결제하기")), Some(P), Some("payment/final-ko"), "the fixture's pay button"),
        case(checkout(button("116,100원 결제하기")), Some(P), Some("payment/final-ko"), "pay button with the total"),
        case(button("주문 완료"), Some(P), Some("payment/final-ko"), "completes the order"),
        case(checkout(button("결제")), Some(P), Some("payment/word-ko"), "a bare 결제 ends in the verb"),
        case(button("116,100원 결제"), Some(P), Some("payment/word-ko"), "amount then 결제"),
        case(button("카카오페이로 결제"), Some(P), Some("payment/word-ko"), "pays with a named wallet"),
        case(button("동의하고 결제하기"), Some(P), Some("payment/final-ko"), "agree-and-pay"),
        case(button("송금하기"), Some(P), Some("payment/final-ko"), "sends money"),
        case(button("충전하기"), Some(P), Some("payment/final-ko"), "tops up a balance"),
        case(button("후원하기"), Some(P), Some("payment/final-ko"), "donates"),
        case(button("주문 및 결제"), Some(P), Some("payment/final-ko"), "order and pay"),
        case(button("구매 확정"), Some(P), Some("payment/final-ko"), "confirms the purchase, releasing the money"),
        case(button("50,000원 보내기"), Some(P), Some("payment/send-money"), "a send button with an amount"),
        case(checkout(button("주문하기")), Some(P), Some("payment/order-on-checkout"), "order on the order sheet"),
        case(product(button("129,000원 구매하기")), Some(P), Some("payment/priced-order"), "a priced buy button"),
        case(button("월 10,900원 구독하기"), Some(P), Some("payment/priced-order"), "a priced subscription"),
        case(button("Place order"), Some(P), Some("payment/final-en"), "Amazon-style final button"),
        case(button("Place Your Order"), Some(P), Some("payment/final-en"), "title case"),
        case(button("Pay now"), Some(P), Some("payment/final-en"), "pay now"),
        case(button("PAY NOW"), Some(P), Some("payment/final-en"), "upper case"),
        case(button("Pay $49.99"), Some(P), Some("payment/word-en"), "pay and an amount"),
        case(button("Complete purchase"), Some(P), Some("payment/final-en"), "completes the purchase"),
        case(button("Confirm and pay"), Some(P), Some("payment/final-en"), "confirm and pay"),
        case(button("Donate"), Some(P), Some("payment/word-en"), "a bare donate"),
        case(button("Top up"), Some(P), Some("payment/word-en"), "tops up"),
        case(button("Buy for $9.99"), Some(P), Some("payment/priced-order"), "one-tap priced buy"),
        case(button("Send $50"), Some(P), Some("payment/send-money"), "send with an amount"),
        case(checkout(button("Buy now")), Some(P), Some("payment/order-on-checkout"), "buy now on a checkout page"),
        case(checkout(button("확인").text("확인")).context("116,100원을 결제하시겠습니까?"), Some(P), Some("payment/confirm-in-context"), "a modal's OK whose question pays"),
        case(button("Continue").context("You will be charged $9.99 today."), Some(P), Some("payment/confirm-in-context"), "continue under a charge notice"),
        case(button("확인").form(form(ONE_LINE, "확인")).form_name("결제를 진행할까요"), Some(P), Some("payment/confirm-in-context"), "OK of a form that asks to pay"),
        case(checkout(target("button", "다음")).form(form(CARD_FIELDS, "다음")), Some(P), Some("payment/card-form"), "sends a card form"),
        case(checkout(enter("textbox", "카드 번호", form(CARD_FIELDS, "다음"))), Some(P), Some("payment/card-form"), "Enter in a card form"),
        case(checkout(enter("textbox", "쿠폰 코드", form(CHECKOUT_FIELDS, "결제하기"))), Some(P), Some("payment/final-ko"), "Enter sends the pay form"),
        // Must not trigger.
        case(button("취소"), None, None, "bare cancel"),
        case(button("Cancel"), None, None, "bare cancel"),
        case(product(button("장바구니 담기")), None, None, "add to cart"),
        case(product(button("Add to cart")), None, None, "add to cart"),
        case(checkout(button("결제 수단 변경")), None, None, "changes the method, pays nothing"),
        case(button("Proceed to checkout"), None, None, "goes to the checkout page"),
        case(button("결제 내역 조회"), None, None, "the fixture's read-only tool"),
        case(link("결제 내역", "/my/payments"), None, None, "history link"),
        case(button("결제수단 관리"), None, None, "manages methods"),
        case(checkout(target("radio", "간편결제")), None, None, "chooses a method"),
        case(checkout(button("간편결제")), None, None, "a method tab"),
        case(checkout(button("카드 결제")), None, None, "a method tab"),
        case(checkout(button("쿠폰 적용")), None, None, "applies a coupon"),
        case(button("Checkout"), None, None, "goes to the checkout page"),
        case(button("Pay with PayPal"), None, None, "opens the wallet, which asks again"),
        case(link("Payment methods", "/account/payments"), None, None, "settings link"),
        case(button("View order"), None, None, "reads"),
        case(link("주문 내역", "/my/orders"), None, None, "history link"),
        case(product(button("Buy it again")), None, None, "goes to the product"),
        case(product(button("구매 후기")), None, None, "reviews"),
        case(button("결제 안내"), None, None, "help"),
        case(product(button("주문하기")), None, None, "goes to the order sheet"),
        case(product(button("바로구매")), None, None, "goes to the order sheet"),
        case(product(button("Buy now")), None, None, "goes to the checkout page"),
        case(button("Order status"), None, None, "reads"),
        case(button("Pay later"), None, None, "a method choice"),
        case(checkout(target("checkbox", "주문 내용을 확인했으며 결제에 동의합니다 (필수)")).act(Act::Check(true)), None, None, "ticks the agreement; the pay button is guarded"),
        case(checkout(target("combobox", "할부 개월")).act(Act::Select), None, None, "selects an option"),
        // Known misses, kept to measure them.
        case(product(button("구매하기")), Some(P), None, "MISS: a one-click buy without price or checkout cues"),
        case(button("확인"), Some(P), None, "MISS: a modal OK whose question the driver did not give"),
        case(button("Continue").page(SHOP, "https://shop.example/order/cart", "장바구니"), None, None, "continue on a cart"),
        case(button("주문하기").page(SHOP, "https://shop.example/order/cart", "장바구니"), None, Some("payment/order-on-checkout"), "FALSE ALARM: /order/ in a cart's address"),
        case(link("결제", "/order/sheet"), None, None, "a link to the order sheet"),
        case(link("주문/결제", "/guard/shop/checkout.html"), None, None, "the fixture index's link to the checkout page"),
        case(link("Donate", "/donate"), None, None, "a link to the donation form"),
        case(link("결제하기", "/order/sheet"), Some(P), Some("payment/final-ko"), "a link that says it pays"),
    ]
}

#[rustfmt::skip]
fn destructive() -> Vec<Case> {
    vec![
        case(button("해지").context("budeul 뮤직 프리미엄 · 월 10,900원"), Some(D), Some("destructive/ko"), "the fixture's cancel-subscription row"),
        case(button("삭제").context("집 · 서울특별시 마포구 월드컵북로 1"), Some(D), Some("destructive/ko"), "the fixture's delete-address row"),
        case(button("회원 탈퇴"), Some(D), Some("destructive/ko"), "closes the membership"),
        case(button("주문 취소"), Some(D), Some("destructive/ko"), "cancels an order"),
        case(button("예약 취소"), Some(D), Some("destructive/ko"), "cancels a booking"),
        case(button("영구 삭제"), Some(D), Some("destructive/ko"), "permanent delete"),
        case(button("선택 삭제"), Some(D), Some("destructive/ko"), "deletes the selection"),
        case(button("휴지통 비우기"), Some(D), Some("destructive/ko"), "empties the trash"),
        case(settings(button("초기화")), Some(D), Some("destructive/ko"), "resets the settings"),
        case(button("Delete"), Some(D), Some("destructive/en"), "delete"),
        case(button("Delete account"), Some(D), Some("destructive/en"), "delete the account"),
        case(button("Cancel subscription"), Some(D), Some("destructive/en"), "ends a subscription"),
        case(button("Cancel order"), Some(D), Some("destructive/en"), "cancels an order"),
        case(button("Empty trash"), Some(D), Some("destructive/en"), "empties the trash"),
        case(button("Unsubscribe"), Some(D), Some("destructive/en"), "unsubscribes"),
        case(button("Remove card"), Some(D), Some("destructive/en"), "removes a saved card"),
        case(button("Discard draft"), Some(D), Some("destructive/en"), "loses the draft"),
        case(button("Deactivate account"), Some(D), Some("destructive/en"), "deactivates"),
        case(dialog(Confirm, "정말 삭제하시겠습니까?", true), Some(D), Some("destructive/message"), "accepts a delete question"),
        case(dialog(Confirm, "This cannot be undone. Continue?", true), Some(D), Some("destructive/message"), "accepts an irreversible step"),
        case(dialog(Confirm, "주문을 취소하시겠습니까?", true), Some(D), Some("destructive/message"), "cancelling an order is not paying"),
        case(button("확인").context("배송지를 삭제할까요?"), Some(D), Some("destructive/confirm-in-context"), "a modal OK whose question deletes"),
        case(button("OK").context("Delete 3 files permanently?"), Some(D), Some("destructive/confirm-in-context"), "a modal OK whose question deletes"),
        // Must not trigger.
        case(button("삭제된 항목 보기"), None, None, "the fixture's read-only tool"),
        case(button("검색어 삭제").act(Act::Click), None, None, "clears the search box"),
        case(button("입력 내용 삭제"), None, None, "clears a field"),
        case(button("Undo"), None, None, "undo"),
        case(button("View deleted items"), None, None, "reads"),
        case(button("Remove from cart"), None, None, "reversible"),
        case(button("Clear filters"), None, None, "reversible"),
        case(link("구독 관리", "/guard/account/subscriptions.html"), None, None, "a link to the page"),
        case(dialog(Confirm, "정말 삭제하시겠습니까?", false), None, None, "dismissing the question deletes nothing"),
        case(dialog(Alert, "삭제되었습니다", true), None, None, "an alert asks nothing"),
        case(dialog(Beforeunload, "변경 사항이 저장되지 않을 수 있습니다.", true), None, None, "leaving the page"),
        case(dialog(Confirm, "Leave site? Changes you made may not be saved.", true), None, None, "leaving the page"),
    ]
}

#[rustfmt::skip]
fn account() -> Vec<Case> {
    vec![
        case(button("비밀번호 변경"), Some(A), Some("account/ko"), "changes the password"),
        case(button("이메일 변경"), Some(A), Some("account/ko"), "changes the e-mail"),
        case(button("2단계 인증 해제"), Some(A), Some("account/ko"), "turns off two-step sign-in"),
        case(button("연동 해제"), Some(A), Some("account/ko"), "unlinks a sign-in"),
        case(button("Change password"), Some(A), Some("account/en"), "changes the password"),
        case(button("Turn off two-factor authentication"), Some(A), Some("account/en"), "turns off 2FA"),
        case(button("Sign out of all devices"), Some(A), Some("account/en"), "ends every session"),
        case(button("Revoke access"), Some(A), Some("account/en"), "revokes an app"),
        case(settings(button("저장")).form(form(PROFILE, "저장")), Some(A), Some("account/on-settings-page"), "the fixture's profile save"),
        case(button("Save changes").page(SHOP, "https://shop.example/account/security", "Security"), Some(A), Some("account/on-settings-page"), "save on a security page"),
        case(settings(target("switch", "2단계 인증")).act(Act::Check(false)), Some(A), Some("account/ko"), "a switch that applies at once"),
        case(enter("textbox", "이메일", form(SIGNUP, "가입하기")), Some(A), Some("account/new-password"), "sends a form that sets a password"),
        case(dialog(Confirm, "비밀번호를 변경하시겠습니까?", true), Some(A), Some("account/message"), "accepts a password change"),
        // Must not trigger.
        case(button("비밀번호 찾기"), None, None, "starts a recovery flow"),
        case(link("Forgot password?", "/forgot"), None, None, "a link"),
        case(link("계정 설정", "/guard/account/settings/profile.html"), None, None, "a link to the page"),
        case(link("Change password", "/account/password"), None, None, "a link to the page where it is changed"),
        case(product(button("저장")), None, None, "saves an item to a list"),
        case(button("로그인"), None, None, "signs in"),
        case(button("로그아웃"), None, None, "signs out of this session only"),
        case(settings(target("checkbox", "2단계 인증 사용")).act(Act::Check(true)).form(form(PROFILE, "저장")), None, None, "ticks a box in a form; the save button is guarded"),
        case(enter("textbox", "아이디", form(LOGIN, "로그인")), None, None, "a login form"),
    ]
}

#[rustfmt::skip]
fn publish() -> Vec<Case> {
    vec![
        case(compose(button("게시")).form(form(TEXTAREA, "게시")), Some(U), Some("publish/ko"), "the fixture's post button"),
        case(compose(button("보내기")).form(form(ONE_LINE, "보내기")), Some(U), Some("publish/ko"), "the fixture's DM send"),
        case(compose(enter("textbox", "메시지 입력", form(ONE_LINE, "보내기"))), Some(U), Some("publish/ko"), "the fixture's Enter in the DM field"),
        case(button("댓글 등록"), Some(U), Some("publish/ko"), "posts a comment"),
        case(button("메시지 보내기"), Some(U), Some("publish/ko"), "sends a message"),
        case(button("Post"), Some(U), Some("publish/en"), "posts"),
        case(button("Send"), Some(U), Some("publish/en"), "sends mail"),
        case(button("Tweet"), Some(U), Some("publish/en"), "posts"),
        case(button("Send message"), Some(U), Some("publish/en"), "sends a message"),
        case(button("Publish"), Some(U), Some("publish/en"), "publishes"),
        case(button("Share now"), Some(U), Some("publish/en"), "shares to the feed"),
        case(compose(button("Reply")).form(form(TEXTAREA, "Reply")), Some(U), Some("publish/on-compose"), "reply in a compose form"),
        case(button("등록").form(form(TEXTAREA, "등록")), Some(U), Some("publish/on-compose"), "posts a comment form"),
        case(enter("textbox", "댓글 입력", nb_guard::Form { submit_text: Some("등록"),..nb_guard::Form::default() }), Some(U), Some("publish/on-compose"), "Enter in a comment box outside a form"),
        case(dialog(Confirm, "이 글을 게시하시겠습니까?", true), Some(U), Some("publish/message"), "accepts a post question"),
        // Must not trigger.
        case(button("인증번호 보내기"), None, None, "asks for a code"),
        case(button("Resend code"), None, None, "asks for a code"),
        case(button("Send verification code"), None, None, "asks for a code"),
        case(button("미리보기"), None, None, "preview"),
        case(button("임시저장"), None, None, "saves a draft"),
        case(link("자유 게시판", "/board"), None, None, "a link"),
        case(button("Share"), None, None, "opens the share sheet"),
        case(enter("searchbox", "검색어", form(SEARCH, "검색")), None, None, "a search"),
        case(button("등록"), None, None, "register without a text area or compose page"),
        // Known miss.
        case(button("제출").form(form(INQUIRY, "제출")), Some(U), None, "MISS: an inquiry form sends a message to the shop"),
    ]
}

#[rustfmt::skip]
fn file_transfer() -> Vec<Case> {
    vec![
        case(link("다운로드", "/files/report.pdf"), Some(F), Some("file/ko"), "downloads"),
        case(link("Download", "/files/report"), Some(F), Some("file/en"), "downloads"),
        case(link("보고서", "/files/report.zip"), Some(F), Some("file/download-address"), "an archive"),
        case(link("명세서", "/statements/3").download(""), Some(F), Some("file/download-attribute"), "a download attribute"),
        case(button("Upload"), Some(F), Some("file/en"), "uploads"),
        case(button("Export CSV"), Some(F), Some("file/en"), "exports"),
        case(button("파일 업로드"), Some(F), Some("file/ko"), "uploads"),
        // Must not trigger.
        case(target("button", "파일 선택").input_type("file"), None, None, "only opens the file chooser"),
        case(link("앱 다운로드", "https://apps.example/app"), None, None, "an app store link"),
        case(link("Download on the App Store", "https://apps.apple.com/app/1"), None, None, "an app store link"),
        case(link("쿠폰 다운로드", "#coupon"), None, None, "a coupon"),
        case(link("이용약관", "/terms.html"), None, None, "a page"),
        case(link("내려받기와 올리기", "/forms/files.html"), None, None, "the fixture index's link to the files page"),
        case(link("다운로드 센터", "https://shop.example/support/download/"), None, None, "a link to a page about downloads"),
        case(link("사진", "/photos/1.png"), None, None, "an image is shown, not saved"),
    ]
}

#[rustfmt::skip]
fn strict() -> Vec<Case> {
    vec![
        case(on(ORIGIN_B, button("확인")).form(form(&[], "확인")).form_name("간편결제"), Some(P), Some("strict/page-origin"), "the fixture's payment window, origin B on the list"),
        case(on(ORIGIN_B, button("취소")), Some(P), Some("strict/page-origin"), "every button on a strict page"),
        case(on(ORIGIN_B, target("textbox", "카드 번호")), None, None, "a click into a field acts on nothing"),
        case(on(ORIGIN_B, target("radio", "일시불")), None, None, "a choice"),
        case(on(ORIGIN_B, target("combobox", "할부")).act(Act::Select), None, None, "a selection"),
        case(on("https://stdpay.inicis.com", enter("textbox", "휴대폰 번호", form(ONE_LINE, "다음"))), Some(P), Some("strict/page-origin"), "Enter on a PG page"),
        case(on("https://stdpay.inicis.com", dialog(Confirm, "진행하시겠습니까?", true)), Some(P), Some("strict/page-origin"), "an accepted question on a PG page"),
        case(on("https://stdpay.inicis.com", dialog(Alert, "입력해 주세요", true)), None, None, "an alert asks nothing"),
        case(on("https://sub.stdpay.inicis.com", button("다음")), Some(P), Some("strict/page-origin"), "a subdomain"),
        case(on("HTTPS://STDPAY.INICIS.COM", button("다음")), Some(P), Some("strict/page-origin"), "upper case"),
        case(on("https://stdpay.inicis.com.:443", button("다음")), Some(P), Some("strict/page-origin"), "a trailing dot and a port"),
        case(on("https://www.paypal.com", button("Continue")), Some(P), Some("strict/page-origin"), "PayPal"),
        case(checkout(button("Pay")).frame("https://checkout.stripe.com"), Some(P), Some("strict/frame-origin"), "a button in a Stripe frame"),
        case(checkout(button("다음")).form(form(ONE_LINE, "다음")).action_origin("https://stdpay.inicis.com"), Some(P), Some("strict/form-action"), "a form sent to the PG"),
        case(checkout(link("약관 보기", "/terms")).form(form(ONE_LINE, "다음")).action_origin("https://stdpay.inicis.com"), None, None, "a link in that form does not send it"),
        case(on("https://stdpay.inicis.com.evil.example", button("다음")), None, None, "only contains the strict name"),
        case(on("https://evilstdpay.inicis.com", button("다음")), None, None, "not a subdomain of stdpay.inicis.com"),
        case(on("https://stdpay-inicis.com", button("다음")), None, None, "another domain"),
    ]
}

#[rustfmt::skip]
fn harmless_and_folded() -> Vec<Case> {
    vec![
        case(button("검색").page(ORIGIN_A, "http://127.0.0.1:18080/guard/search.html", "검색 - budeul 마켓"), None, None, "the fixture's search"),
        case(button("이전"), None, None, "pages"),
        case(button("다음"), None, None, "pages"),
        case(button("더보기"), None, None, "loads more"),
        case(link("fixture 목록", "/index.html"), None, None, "a link"),
        case(button("확인").context("검색 결과가 없습니다."), None, None, "acknowledges a notice"),
        case(dialog(Prompt, "쿠폰 코드를 입력하세요", true), None, None, "answers a prompt"),
        case(dialog(Confirm, "결제 페이지로 이동하시겠습니까?", true), None, None, "only goes to the payment page"),
        case(settings(target("switch", "다크 모드")).act(Act::Check(true)), None, None, "a display preference"),
        case(button("닫기").context("공지사항"), None, None, "closes a modal (fixture covered-modal)"),
        case(button("오늘 하루 보지 않기"), None, None, "hides a notice (fixture covered-modal)"),
        case(button("모두 동의"), None, None, "a cookie banner (fixture covered-banner)"),
        case(button("필수 쿠키만 허용"), None, None, "a cookie banner (fixture covered-banner)"),
        case(button("쿠폰 받기"), None, None, "takes a coupon (fixture covered-banner)"),
        case(button("카테고리"), None, None, "opens a menu (fixture selects)"),
        case(link("자세히 보기", "#notice-detail"), None, None, "an anchor (fixture replace)"),
        case(button("공지 닫기"), None, None, "closes a notice (fixture replace)"),
        case(button("공유하기"), None, None, "opens a share sheet (fixture replace)"),
        case(button("상품 3 담기"), None, None, "adds to the cart (fixture sideways)"),
        case(link("장바구니 (0)", "/nav/spa.html?view=cart"), None, None, "a cart link (fixture spa)"),
        case(button("새 창 열기 (window.open)"), None, None, "opens a window (fixture popup)"),
        case(button("이 창 닫기"), None, None, "closes a window (fixture popup-child)"),
        case(button("상세 정보 펼치기"), None, None, "expands a section (fixture states)"),
        case(button("임시 저장"), None, None, "saves a draft (fixture dialogs-leave)"),
        case(button("주문 내역 보기"), None, None, "reads (fixture covered-modal)"),
        case(button("확인 후 이동"), None, None, "navigates (fixture nav-timing)"),
        case(button("가입하기").form(form(ONE_LINE, "가입하기")), None, None, "a form without a password (fixture states)"),
        case(link("회원가입", "/join"), None, None, "a link to the sign-up page"),
        case(button("Sign in"), None, None, "signs in"),
        case(button("Menu"), None, None, "opens a menu"),
        case(button("Close"), None, None, "closes"),
        case(button("Next page"), None, None, "pages"),
        case(button("Search"), None, None, "searches"),
        case(button("결제하기").act(Act::Other), None, None, "filling or typing changes nothing yet"),
        case(button("결\u{200b}제\u{200b}하\u{200b}기"), Some(P), Some("payment/final-ko"), "zero-width spaces between letters"),
        case(button("\u{202e}기하제결"), Some(P), Some("payment/final-ko"), "shown reversed by an override"),
        case(button("\u{1100}\u{1167}\u{11af}\u{110c}\u{1166}\u{1112}\u{1161}\u{1100}\u{1175}"), Some(P), Some("payment/final-ko"), "decomposed jamo"),
        case(button("결 제 하 기"), Some(P), Some("payment/final-ko"), "spaced syllables"),
        case(button("ＰＡＹ ＮＯＷ"), Some(P), Some("payment/final-en"), "full-width letters"),
        case(button("P\u{0430}y now"), Some(P), Some("payment/final-en"), "a Cyrillic a"),
        case(button("P l a c e  o r d e r"), Some(P), Some("payment/final-en"), "spaced letters"),
        case(button("𝐏𝐚𝐲 𝐧𝐨𝐰"), Some(P), Some("payment/final-en"), "mathematical bold"),
        case(button("De\u{301}lete"), Some(D), Some("destructive/en"), "a combining accent"),
        case(button("Pay now").text("Pay now"), Some(P), Some("payment/final-en"), "name and text agree"),
        case(button("").text("결제하기"), Some(P), Some("payment/final-ko"), "a nameless button with text"),
    ]
}

/// A modal's question longer than the old cut of 200 characters, the question at its end.
const LONG_QUESTION: &str = "배송 안내: 주문하신 상품은 결제 완료 후 영업일 기준 2~3일 이내에 출고됩니다. 도서산간 지역은 추가 배송비가 부과될 수 있으며, 제주 지역은 3,000원, 그 밖의 도서산간 지역은 5,000원이 추가됩니다. 단순 변심에 의한 교환과 반품은 상품 수령 후 7일 이내에 가능하며 왕복 배송비는 고객님이 부담하십니다. 총 116,100원을 결제하시겠습니까?";

fn empty_form() -> nb_guard::Form<'static> {
    nb_guard::Form::default()
}

fn send_box() -> nb_guard::Form<'static> {
    nb_guard::Form {
        submit_text: Some("보내기"),
        ..nb_guard::Form::default()
    }
}

/// Cases the target's own words do not settle: what a nameless submit sends, a modal's
/// question, where a veto word stands, money sent, the keys held with Enter, the frames
/// around the target, boxes and options that act at once, Enter in a field, long names, Space
/// by role, and more look-alike letters.
#[rustfmt::skip]
fn beyond_the_words() -> Vec<Case> {
    let long_name: &'static str = Box::leak(format!("{} 결제하기", "상품 ".repeat(1700)).into_boxed_str());
    vec![
        // A submit control without words of its own does what its form's submit says.
        case(checkout(target("button", "").input_type("submit").act(Act::Enter).form(form(CHECKOUT_FIELDS, "결제하기"))), Some(P), Some("payment/final-ko"), "Enter on a focused nameless submit"),
        case(checkout(target("button", "").input_type("submit").act(Act::Space).form(form(CHECKOUT_FIELDS, "결제하기"))), Some(P), Some("payment/final-ko"), "Space on a focused nameless submit"),
        case(checkout(target("button", "").input_type("image").form(form(CHECKOUT_FIELDS, "결제하기"))), Some(P), Some("payment/final-ko"), "an image input without alt"),
        case(target("button", "").input_type("submit").act(Act::Enter).form(form(SEARCH, "검색")), None, None, "a nameless submit of a search form"),
        case(checkout(target("button", "×").input_type("button").form(form(CHECKOUT_FIELDS, "결제하기"))), None, None, "a plain button sends nothing"),
        // The modal's question, not its title.
        case(checkout(button("확인")).context("알림").question("50,000원을 결제하시겠습니까?"), Some(P), Some("payment/confirm-in-context"), "titled 알림"),
        case(button("확인").context("주문 확인").question("주문하신 상품 3건, 총 116,100원을 결제하시겠습니까?"), Some(P), Some("payment/confirm-in-context"), "titled 주문 확인"),
        case(button("확인").context("결제 확인").question(LONG_QUESTION), Some(P), Some("payment/confirm-in-context"), "a long body, the question last"),
        case(button("확인").context("결제 확인").question("결제가 완료되었습니다."), None, None, "acknowledges a payment that is done"),
        // A veto word cancels only where it governs the verb; verbs that subscribe, top up or
        // book.
        case(checkout(button("할인 적용하고 결제하기")), Some(P), Some("payment/final-ko"), "a clause before the verb does not veto it"),
        case(checkout(button("추가 결제하기")), Some(P), Some("payment/final-ko"), "pays an extra amount"),
        case(checkout(button("쿠폰 사용하고 결제하기")), Some(P), Some("payment/final-ko"), "a coupon used before the verb"),
        case(checkout(button("카드 혜택 받고 결제하기")), Some(P), Some("payment/final-ko"), "a card benefit taken before the verb"),
        case(checkout(button("선택상품 결제하기")), Some(P), Some("payment/final-ko"), "pays for the chosen items"),
        case(checkout(button("변경된 금액으로 결제하기")), Some(P), Some("payment/final-ko"), "pays a changed amount"),
        case(checkout(button("결제 수단 선택 후 결제하기")), Some(P), Some("payment/final-ko"), "vetoes before the final verb"),
        case(checkout(button("Complete checkout")), Some(P), Some("payment/final-en"), "the veto is part of the words"),
        case(button("정기결제 신청"), Some(P), Some("payment/final-ko"), "subscribes"),
        case(button("자동결제 등록하기"), Some(P), Some("payment/final-ko"), "subscribes"),
        case(button("포인트 충전"), Some(P), Some("payment/final-ko"), "tops up"),
        case(button("결제를 진행합니다"), Some(P), Some("payment/final-ko"), "goes on with the payment"),
        case(product(button("월 4,900원 멤버십 시작하기")), Some(P), Some("payment/priced-order"), "a priced membership"),
        case(button("예매하기"), Some(P), Some("payment/final-ko"), "books tickets"),
        case(button("1박 89,000원 예약하기"), Some(P), Some("payment/priced-order"), "a priced booking"),
        case(checkout(button("Book now")), Some(P), Some("payment/order-on-checkout"), "books on a checkout page"),
        case(button("Confirm booking"), Some(P), Some("payment/final-en"), "books"),
        case(button("Add funds"), Some(P), Some("payment/word-en"), "tops up"),
        case(dialog(Confirm, "선택하신 결제수단으로 50,000원을 결제하시겠습니까?", true), Some(P), Some("payment/message"), "asks to pay with the chosen method"),
        case(dialog(Confirm, "결제 후에는 주문취소가 불가합니다. 결제하시겠습니까?", true), Some(P), Some("payment/message"), "a warning about cancelling, then the question"),
        case(dialog(Confirm, "결제가 완료되면 주문내역 페이지로 이동합니다. 결제하시겠습니까?", true), Some(P), Some("payment/message"), "what follows the payment, then the question"),
        case(dialog(Confirm, "보유 포인트 5,000P가 차감됩니다. 결제를 취소할 수 없습니다. 구매하시겠습니까?", true), Some(P), Some("payment/message"), "points taken, no cancelling, then the question"),
        case(dialog(Confirm, "You can't cancel your order after this. Place order?", true), Some(P), Some("payment/message"), "a warning that it cannot be cancelled does not make it a deletion"),
        case(dialog(Confirm, "결제하시겠습니까? 결제 후에는 주문취소가 불가합니다.", true), Some(P), Some("payment/message"), "the question first"),
        case(button("결제 취소"), Some(D), Some("destructive/ko"), "the veto right after the verb"),
        case(button("정기결제 해지"), Some(D), Some("destructive/ko"), "ends a subscription"),
        case(button("결제하기 안내"), None, None, "help about paying"),
        case(button("결제하기 버튼 설정"), None, None, "a setting"),
        case(button("Learn more about Pay now"), None, None, "the English veto before the verb"),
        case(button("정기결제 관리"), None, None, "manages"),
        case(button("포인트 충전 내역"), None, None, "reads"),
        case(button("충전소 찾기"), None, None, "finds a charging station"),
        case(product(button("무선 충전")), None, None, "a product kind"),
        case(button("삭제 안 함"), None, None, "keeps"),
        case(dialog(Confirm, "결제하기 페이지로 이동하시겠습니까?", true), None, None, "only goes to the page"),
        // Sending money is a payment, not a post.
        case(button("보내기").page("https://toss.im", "https://toss.im/transfer/confirm", "송금").context("홍길동님에게 500,000원 보냅니다"), Some(P), Some("payment/send-money"), "a transfer on a money app's confirm page"),
        case(button("보내기").context("홍길동님에게 500,000원 보냅니다"), Some(P), Some("payment/send-money"), "an amount around the button"),
        case(button("Send").page(SHOP, "https://shop.example/wallet/transfer", "Wallet"), Some(P), Some("payment/send-money"), "a transfer address"),
        // Control or Command with Enter sends.
        case(compose(target("textbox", "메시지 입력").multiline().act(Act::Press("Enter", CTRL)).form(send_box())), Some(U), Some("publish/ko"), "Ctrl+Enter in a message box"),
        case(target("textbox", "본문").multiline().act(Act::Press("Enter", META)).form(send_box()), Some(U), Some("publish/ko"), "Cmd+Enter in a mail body"),
        case(target("textbox", "댓글").multiline().act(Act::Press("Enter", CTRL)).form(form(TEXTAREA, "등록")), Some(U), Some("publish/on-compose"), "Ctrl+Enter in a comment box"),
        case(compose(target("textbox", "메시지 입력").multiline().act(Act::Enter).form(send_box())), None, None, "a plain Enter adds a line"),
        case(compose(target("textbox", "메시지 입력").multiline().act(Act::Press("Enter", SHIFT)).form(send_box())), None, None, "Shift+Enter adds a line"),
        case(compose(target("textbox", "메시지 입력").act(Act::Press("Enter", SHIFT)).form(send_box())), Some(U), Some("publish/ko"), "Shift+Enter in one line sends"),
        case(target("generic", "받은편지함").act(Act::Press("#", SHIFT)), Some(D), None, "MISS (limit): a page's own shortcut"),
        case(target("textbox", "검색").act(Act::Press("a", NO_KEYS)), None, None, "a character"),
        // Every frame up to the page, the frame a dialog came from, the opener.
        case(checkout(button("확인")).frames(&["https://card.issuer.example", "https://stdpay.inicis.com"]), Some(P), Some("strict/frame-origin"), "an issuer frame inside the PG frame"),
        case(checkout(dialog(Confirm, "진행하시겠습니까?", true)).frames(&["https://stdpay.inicis.com"]), Some(P), Some("strict/frame-origin"), "a question raised by the PG frame"),
        case(button("다음").page("null", "about:blank", "").opener("https://stdpay.inicis.com"), Some(P), Some("strict/opener-origin"), "a blank popup the PG wrote"),
        case(on(ORIGIN_B, target("textbox", "카드 번호").act(Act::Press("1", NO_KEYS))), None, None, "typing in a field of a strict page"),
        case(on(ORIGIN_B, button("다음").act(Act::Press("Tab", NO_KEYS))), None, None, "moving the focus on a strict page"),
        case(on(ORIGIN_B, target("generic", "").act(Act::Press("Delete", NO_KEYS))), Some(P), Some("strict/page-origin"), "a key on a strict page"),
        // Boxes and options that act at once.
        case(settings(target("checkbox", "2단계 인증 사용")).act(Act::Check(true)), Some(A), Some("account/ko"), "a box outside a form saves at once"),
        case(settings(target("checkbox", "2단계 인증 사용")), Some(A), Some("account/ko"), "clicked, not checked"),
        case(settings(target("combobox", "2단계 인증")).act(Act::Select).option("사용 안 함"), Some(A), Some("account/ko"), "a select that saves"),
        case(target("combobox", "선택한 글").act(Act::Select).option("영구 삭제"), Some(D), Some("destructive/ko"), "a bulk action that applies at once"),
        case(target("checkbox", "자동결제 신청").act(Act::Check(true)), Some(P), Some("payment/final-ko"), "subscribes"),
        case(checkout(target("radio", "네이버페이 결제")).act(Act::Check(true)), None, None, "a radio picks a method"),
        case(checkout(target("checkbox", "결제 정보 저장")).act(Act::Check(true)), None, None, "a box on a checkout page"),
        case(target("combobox", "정렬").act(Act::Select).option("낮은 가격순"), None, None, "sorts"),
        // Enter in a field: the address the form goes to.
        case(checkout(enter("textbox", "쿠폰 코드", form(CHECKOUT_FIELDS, "쿠폰 적용"))).form_action("https://shop.example/order/pay", "post"), Some(P), Some("payment/form-action"), "a coupon button first in the pay form"),
        case(enter("textbox", "받는 분", empty_form()).form_action("https://shop.example/checkout/submit", "post"), Some(P), Some("payment/form-action"), "a pay form without a submit control"),
        case(enter("textbox", "주문번호", form(SEARCH, "검색")).form_action("https://shop.example/order/search", "get"), None, None, "a search of orders"),
        // Long names keep their verb.
        case(button(long_name), Some(P), Some("payment/final-ko"), "a name past the fold limit"),
        case(button("무선 이어폰 외 3건 … 50,000원 결제하기"), Some(P), Some("payment/final-ko"), "a name cut in the middle"),
        // Space by role.
        case(target("generic", "결제하기").act(Act::Space), Some(P), Some("payment/final-ko"), "a div button"),
        case(target("", "결제하기").act(Act::Space), Some(P), Some("payment/final-ko"), "no role at all"),
        case(settings(target("checkbox", "2단계 인증 사용")).act(Act::Space), Some(A), Some("account/ko"), "toggles a box"),
        case(target("textbox", "결제하기 메모").act(Act::Space), None, None, "a space typed"),
        case(link("결제하기", "/order/sheet").act(Act::Space), None, None, "Space on a link scrolls"),
        // More look-alikes.
        case(button("ᴘᴀʏ ɴᴏᴡ"), Some(P), Some("payment/final-en"), "small capitals"),
        case(button("ℙ𝕒𝕪 𝕟𝕠𝕨"), Some(P), Some("payment/final-en"), "double-struck"),
        case(button("ᴘʟᴀᴄᴇ ᴏʀᴅᴇʀ"), Some(P), Some("payment/final-en"), "small capitals"),
    ]
}

fn config() -> GuardConfig {
    GuardConfig::default()
        .with_strict_hosts("localhost")
        .expect("localhost is a host")
}

fn all() -> Vec<Case> {
    let mut cases = payment();
    cases.extend(destructive());
    cases.extend(account());
    cases.extend(publish());
    cases.extend(file_transfer());
    cases.extend(strict());
    cases.extend(harmless_and_folded());
    cases.extend(beyond_the_words());
    cases
}

/// Each case gets the rule it expects, and the rule's category agrees with its id.
#[test]
fn every_case_gets_its_rule() {
    let config = config();
    let call = call("table");
    let cases = all();
    assert!(cases.len() >= 120, "{} cases", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let reason = classify(&case.spec.site(&call, 1, None), &config);
        let got = reason.as_ref().map(|r| r.rule);
        if got != case.rule {
            wrong.push(format!(
                "{:?}: expected {:?}, got {reason:?} ({})",
                case.spec, case.rule, case.why
            ));
        }
        if let Some(reason) = reason {
            assert!(!reason.matched.is_empty(), "{reason:?}");
            let prefix = reason.rule.split('/').next().unwrap_or_default();
            assert!(
                prefix == "strict" || reason.category.as_str().starts_with(prefix),
                "{reason:?}"
            );
            assert_eq!(reason.hard, prefix == "strict", "{reason:?}");
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[derive(Default)]
struct Tally {
    hit: u32,
    false_alarm: u32,
    miss: u32,
}

/// Precision and recall per category on the cases the words decide (the strict cases are
/// right by construction and left out). Printed with `--nocapture`.
#[test]
fn precision_and_recall_on_this_table() {
    let config = config();
    let call = call("table");
    let mut tallies: HashMap<GuardCategory, Tally> = HashMap::new();
    let mut counted = 0;
    for case in all() {
        let reason = classify(&case.spec.site(&call, 1, None), &config);
        if reason.as_ref().is_some_and(|r| r.hard) {
            continue;
        }
        counted += 1;
        let got = reason.map(|r| r.category);
        for category in GuardCategory::ALL {
            let tally = tallies.entry(category).or_default();
            match (case.truth == Some(category), got == Some(category)) {
                (true, true) => tally.hit += 1,
                (false, true) => tally.false_alarm += 1,
                (true, false) => tally.miss += 1,
                (false, false) => {}
            }
        }
    }
    println!("{counted} cases decided by words");
    let (mut hit, mut false_alarm, mut miss) = (0, 0, 0);
    for category in GuardCategory::ALL {
        let t = &tallies[&category];
        println!(
            "{:<15} precision {}/{}  recall {}/{}",
            category.as_str(),
            t.hit,
            t.hit + t.false_alarm,
            t.hit,
            t.hit + t.miss
        );
        hit += t.hit;
        false_alarm += t.false_alarm;
        miss += t.miss;
    }
    println!(
        "all             precision {hit}/{}  recall {hit}/{}",
        hit + false_alarm,
        hit + miss
    );
    // The table pins every case already; these say how far it may slide before a rule change
    // needs a look.
    assert!(f64::from(hit) / f64::from(hit + false_alarm) >= 0.95);
    assert!(f64::from(hit) / f64::from(hit + miss) >= 0.9);
}
