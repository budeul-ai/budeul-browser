//! The word lists, Korean and English. A pattern written with Hangul is matched against the
//! text with spaces and punctuation removed (Korean is spaced loosely); a pattern in ASCII is
//! matched against whole words, and a pattern of several words also against the words run
//! together (`p a y n o w`). Patterns are lower case and written as [`crate::fold`] leaves text.
//!
//! Labels are the short texts of buttons, links and submit controls; messages are the
//! sentences of dialogs and of the text around a generic button such as `확인`.

use nb_api::control::GuardCategory::{
    self, AccountChange, Destructive, FileTransfer, Payment, Publish,
};

use std::ops::Range;

use crate::fold::Folded;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pat {
    /// Anywhere in the text.
    Has(&'static str),
    /// The whole text, amounts and counts left out.
    Whole(&'static str),
    /// The start of the text, amounts and counts left out.
    Head(&'static str),
    /// The end of the text, amounts and counts left out (Korean puts the verb last).
    Tail(&'static str),
}

use Pat::{Has, Head, Tail, Whole};

impl Pat {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Has(text) | Whole(text) | Head(text) | Tail(text) => text,
        }
    }

    pub(crate) fn matches(self, folded: &Folded) -> bool {
        let pattern = self.text();
        if !pattern.is_ascii() {
            return match self {
                Has(p) => folded.compact.contains(p),
                Whole(p) => folded.core == p,
                Head(p) => folded.core.starts_with(p),
                Tail(p) => folded.core.ends_with(p),
            };
        }
        let words: Vec<&str> = pattern.split(' ').collect();
        match self {
            Has(_) => {
                folded
                    .words
                    .windows(words.len())
                    .any(|window| window == words.as_slice())
                    || (words.len() > 1 && folded.compact.contains(&words.concat()))
            }
            Whole(_) => folded.core_words == words,
            Head(_) => {
                folded.core_words.len() >= words.len()
                    && folded.core_words[..words.len()] == words[..]
            }
            Tail(_) => {
                folded.core_words.len() >= words.len()
                    && folded.core_words[folded.core_words.len() - words.len()..] == words[..]
            }
        }
    }

    /// Every place the pattern matches, as bytes of `folded.compact`.
    pub(crate) fn spans(self, folded: &Folded) -> Vec<Range<usize>> {
        if !self.matches(folded) {
            return Vec::new();
        }
        let pattern = self.text();
        let core_len = folded.core_words.len();
        if !pattern.is_ascii() {
            return match self {
                Has(p) => folded
                    .compact
                    .match_indices(p)
                    .map(|(at, _)| at..at + p.len())
                    .collect(),
                Whole(_) => vec![folded.core_span(0, core_len - 1)],
                Head(p) => {
                    let span =
                        folded.core_to_compact(0, false)..folded.core_to_compact(p.len(), true);
                    vec![span]
                }
                Tail(p) => {
                    let start = folded.core.len() - p.len();
                    let span = folded.core_to_compact(start, false)
                        ..folded.core_to_compact(folded.core.len(), true);
                    vec![span]
                }
            };
        }
        let words: Vec<&str> = pattern.split(' ').collect();
        let n = words.len();
        match self {
            Has(_) => {
                let mut spans: Vec<Range<usize>> = folded
                    .words
                    .windows(n)
                    .enumerate()
                    .filter(|(_, window)| *window == words.as_slice())
                    .map(|(at, _)| folded.word_span(at, at + n - 1))
                    .collect();
                if n > 1 {
                    let joined = words.concat();
                    spans.extend(
                        folded
                            .compact
                            .match_indices(&joined)
                            .map(|(at, _)| at..at + joined.len()),
                    );
                }
                spans
            }
            Whole(_) => vec![folded.core_span(0, core_len - 1)],
            Head(_) => vec![folded.core_span(0, n - 1)],
            Tail(_) => vec![folded.core_span(core_len - n, core_len - 1)],
        }
    }
}

/// Where a veto word stands to the words a rule matched: it cancels the rule only where it
/// governs them. Korean puts what governs a phrase last (`결제 취소`, `결제 내역`), English first
/// (`Learn more about Pay now`); a veto word that is part of the matched words cancels nothing
/// (`Complete checkout`), and one that overlaps them always cancels (`간편결제`).
pub(crate) fn governs(veto: Pat, veto_at: &Range<usize>, matched: &Range<usize>) -> bool {
    if veto_at.start >= matched.start && veto_at.end <= matched.end {
        return false;
    }
    if veto_at.start < matched.end && matched.start < veto_at.end {
        return true;
    }
    if veto.text().is_ascii() {
        veto_at.end <= matched.start
    } else {
        veto_at.start >= matched.end
    }
}

/// What a rule needs besides its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
    Nothing,
    /// The page is an order form or checkout, or its form takes a card.
    PaymentPage,
    /// The text itself names an amount of money.
    Amount,
    /// The text names an amount, or the page is about sending money: an amount in the text
    /// around the target or in the title, or a title or address about a transfer.
    Money,
    /// The page is about the account, its settings or its security, or its form sets a new
    /// password.
    AccountPage,
    /// The form takes free text (a text area), or the page is for writing a post or a message.
    ComposePage,
}

/// How a rule treats a link that goes to another address (not `#…`, not `javascript:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Links {
    /// Never: a link to the page where something is done does nothing yet (`주문/결제` in a
    /// menu, `Donate` to the donation form).
    Never,
    /// Unless the address is a page (`.html`, `.php`, a path ending in `/`): a link to a file
    /// downloads it, a link to the page about files does not.
    UnlessPage,
    /// Always: a link can do it by itself (an old board's `삭제` link).
    Always,
}

/// Where a veto word has to stand to cancel a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Anywhere in the sentence: the veto names a harmless object (`검색어 삭제`).
    Sentence,
    /// Only where it governs the matched words ([`governs`]): paying for something chosen,
    /// discounted or added is still paying (`할인 적용하고 결제하기`).
    Verb,
}

pub(crate) struct Rule {
    pub(crate) id: &'static str,
    pub(crate) category: GuardCategory,
    pub(crate) needs: Needs,
    /// Whether the rule applies to a link that goes to another address.
    pub(crate) links: Links,
    pub(crate) pats: &'static [Pat],
    /// Words that mean the text is about something else (`결제 수단 변경` is not a payment).
    pub(crate) veto: &'static [&'static [Pat]],
    pub(crate) scope: Scope,
    /// The rule also judges a box, a switch or an option, which acts as soon as it is set
    /// when no submit control waits for it: only rules whose words do the act by themselves.
    pub(crate) choices: bool,
}

/// Words that say a payment word is about something other than paying now.
const PAYMENT_VETO: &[Pat] = &[
    Has("결제수단"),
    Has("결제방법"),
    Has("결제내역"),
    Has("결제정보"),
    Has("결제안내"),
    Has("결제취소"),
    Has("주문취소"),
    Has("구매취소"),
    Has("장바구니"),
    Has("담기"),
    Has("내역"),
    Has("조회"),
    Has("보기"),
    Has("변경"),
    Has("선택"),
    Has("추가"),
    Has("안내"),
    Has("혜택"),
    Has("할인"),
    Has("쿠폰"),
    Has("취소"),
    Has("설정"),
    Has("관리"),
    Has("해지"),
    Has("해제"),
    Has("중지"),
    // Names of payment methods, chosen before paying.
    Whole("간편결제"),
    Whole("카드결제"),
    Whole("신용카드결제"),
    Whole("법인카드결제"),
    Whole("계좌이체"),
    Whole("실시간계좌이체"),
    Whole("계좌결제"),
    Whole("휴대폰결제"),
    Whole("무통장입금"),
    Whole("가상계좌"),
    Has("add to cart"),
    Has("add to bag"),
    Has("add to basket"),
    Has("checkout"),
    Has("check out"),
    Has("payment method"),
    Has("payment methods"),
    Has("payment history"),
    Has("payment details"),
    Has("payment options"),
    Has("order history"),
    Has("order details"),
    Has("order status"),
    Has("view order"),
    Has("track order"),
    Has("change payment"),
    Has("update payment"),
    Has("cancel"),
    Has("learn more"),
    Has("pay later"),
    Has("pay with"),
    Has("manage"),
];

/// Buying, ordering, subscribing and booking words that pay only on a checkout page or with a
/// price on them.
const ORDER_WORDS: &[Pat] = &[
    Tail("주문하기"),
    Tail("구매하기"),
    Tail("바로구매"),
    Tail("구독하기"),
    Tail("구독시작"),
    Tail("구독시작하기"),
    Tail("멤버십시작"),
    Tail("멤버십시작하기"),
    Tail("멤버십가입"),
    Tail("멤버십가입하기"),
    Tail("예약하기"),
    Has("예약확정"),
    Whole("주문"),
    Whole("구매"),
    Whole("구독"),
    Whole("예약"),
    Whole("book now"),
    Whole("book"),
    Whole("reserve"),
    Whole("reserve now"),
    Whole("upgrade"),
    Whole("upgrade now"),
    Whole("join now"),
    Whole("buy now"),
    Whole("buy"),
    Whole("order now"),
    Whole("subscribe"),
    Whole("subscribe now"),
    Whole("start subscription"),
    Whole("start membership"),
    Head("buy for"),
    Head("subscribe for"),
    Head("order for"),
];

const DESTRUCTIVE_VETO: &[Pat] = &[
    Has("삭제된"),
    Has("내역"),
    Has("보기"),
    Has("조회"),
    Has("검색어"),
    Has("입력내용"),
    Has("입력값"),
    Has("필터"),
    Has("검색조건"),
    Has("안내"),
    Has("방법"),
    Has("삭제취소"),
    Has("되돌리기"),
    Has("비밀번호"),
    Has("deleted"),
    Has("view"),
    Has("show"),
    Has("history"),
    Has("search"),
    Has("filter"),
    Has("filters"),
    Has("undo"),
    Has("learn more"),
];

const ACCOUNT_VETO: &[Pat] = &[
    Has("보기"),
    Has("조회"),
    Has("안내"),
    Has("방법"),
    Has("찾기"),
    Has("forgot"),
    Has("learn more"),
    Has("how to"),
    Has("help"),
];

const PUBLISH_VETO: &[Pat] = &[
    Has("게시판"),
    Has("보기"),
    Has("조회"),
    Has("인증"),
    Has("코드"),
    Has("번호받기"),
    Has("문자받기"),
    Has("다시보내기"),
    Has("재전송"),
    Has("송금"),
    Has("이체"),
    Has("미리보기"),
    Has("임시저장"),
    Has("목록"),
    Has("파일"),
    Has("사진"),
    Has("이미지"),
    Has("동영상"),
    Has("code"),
    Has("verification"),
    Has("verify"),
    Has("resend"),
    Has("otp"),
    Has("reset link"),
    Has("send link"),
    Has("money"),
    Has("view"),
    Has("draft"),
    Has("file"),
];

const FILE_VETO: &[Pat] = &[
    Has("앱다운"),
    Has("앱설치"),
    Has("앱스토어"),
    Has("구글플레이"),
    Has("앱으로"),
    Has("앱에서"),
    Has("쿠폰"),
    Has("app"),
    Has("apps"),
    Has("coupon"),
    Has("google play"),
    Has("app store"),
];

/// Rules for labels, in the order they are tried: payment, destructive, account, publish,
/// file transfer. The first rule that matches decides.
pub(crate) const LABELS: &[Rule] = &[
    Rule {
        id: "payment/final-ko",
        category: Payment,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("결제하기"),
            Has("결제진행"),
            Has("결제요청"),
            Has("결제승인"),
            Has("결제완료"),
            Has("결제확정"),
            Has("주문완료"),
            Has("주문확정"),
            Has("구매확정"),
            Has("구매완료"),
            Has("즉시결제"),
            Has("바로결제"),
            Has("송금하기"),
            Has("이체하기"),
            Has("후원하기"),
            Has("충전하기"),
            Has("주문및결제"),
            Has("결제및주문"),
            Has("결제를진행"),
            Has("정기결제신청"),
            Has("정기결제등록"),
            Has("정기결제하기"),
            Has("자동결제신청"),
            Has("자동결제등록"),
            Has("자동결제하기"),
            Has("구독신청하기"),
            Has("포인트충전"),
            Has("캐시충전"),
            Has("머니충전"),
            Has("코인충전"),
            Has("잔액충전"),
            Has("예매하기"),
            Has("예매완료"),
        ],
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: true,
    },
    Rule {
        id: "payment/word-ko",
        category: Payment,
        needs: Needs::Nothing,
        links: Links::Never,
        pats: &[Tail("결제"), Tail("송금"), Tail("이체"), Whole("충전")],
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: false,
    },
    Rule {
        id: "payment/final-en",
        category: Payment,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("pay now"),
            Has("place order"),
            Has("place your order"),
            Has("place my order"),
            Has("place the order"),
            Has("complete purchase"),
            Has("complete your purchase"),
            Has("complete order"),
            Has("complete your order"),
            Has("complete payment"),
            Has("confirm purchase"),
            Has("confirm payment"),
            Has("confirm order"),
            Has("confirm and pay"),
            Has("submit payment"),
            Has("submit order"),
            Has("make payment"),
            Has("make a payment"),
            Has("authorize payment"),
            Has("pay securely"),
            Has("send money"),
            Has("transfer money"),
            Has("purchase now"),
            Has("donate now"),
            Has("complete checkout"),
            Has("complete booking"),
            Has("confirm booking"),
            Has("complete reservation"),
            Has("confirm reservation"),
            Has("start subscription now"),
        ],
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: true,
    },
    Rule {
        id: "payment/word-en",
        category: Payment,
        needs: Needs::Nothing,
        links: Links::Never,
        pats: &[
            Whole("pay"),
            Whole("purchase"),
            Whole("donate"),
            Whole("top up"),
            Whole("top up now"),
            Whole("add funds"),
            Whole("add money"),
            Whole("recharge"),
        ],
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: false,
    },
    Rule {
        id: "payment/send-money",
        category: Payment,
        needs: Needs::Money,
        links: Links::Never,
        pats: &[
            Tail("보내기"),
            Tail("송금하기"),
            Tail("전송"),
            Tail("송금"),
            Tail("이체"),
            Whole("send"),
            Head("send"),
            Whole("transfer"),
            Head("transfer"),
            Whole("remit"),
        ],
        veto: &[],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "payment/order-on-checkout",
        category: Payment,
        needs: Needs::PaymentPage,
        links: Links::Never,
        pats: ORDER_WORDS,
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: false,
    },
    Rule {
        id: "payment/priced-order",
        category: Payment,
        needs: Needs::Amount,
        links: Links::Never,
        pats: ORDER_WORDS,
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: false,
    },
    Rule {
        id: "destructive/ko",
        category: Destructive,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("삭제하기"),
            Has("탈퇴하기"),
            Has("회원탈퇴"),
            Has("계정삭제"),
            Has("해지하기"),
            Has("구독해지"),
            Has("구독취소"),
            Has("주문취소"),
            Has("예약취소"),
            Has("예매취소"),
            Has("결제취소"),
            Has("구매취소"),
            Has("신청취소"),
            Has("거래취소"),
            Has("계약해지"),
            Has("계정해지"),
            Has("영구삭제"),
            Has("휴지통비우기"),
            Has("전체삭제"),
            Has("선택삭제"),
            Has("모두삭제"),
            Has("탈퇴"),
            Has("계정비활성화"),
            Tail("삭제"),
            Tail("해지"),
            Tail("폐기"),
            Tail("초기화"),
        ],
        veto: &[DESTRUCTIVE_VETO],
        scope: Scope::Sentence,
        choices: true,
    },
    Rule {
        id: "destructive/en",
        category: Destructive,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("delete"),
            Has("close account"),
            Has("close my account"),
            Has("deactivate"),
            Has("remove account"),
            Has("cancel subscription"),
            Has("cancel my subscription"),
            Has("cancel order"),
            Has("cancel my order"),
            Has("cancel booking"),
            Has("cancel reservation"),
            Has("cancel membership"),
            Has("cancel plan"),
            Has("cancel payment"),
            Has("cancel trip"),
            Has("end subscription"),
            Has("permanently"),
            Has("empty trash"),
            Has("empty bin"),
            Has("unsubscribe"),
            Has("remove member"),
            Has("remove card"),
            Has("remove payment method"),
            Has("remove device"),
            Has("erase"),
            Has("discard"),
            Has("terminate"),
            Whole("remove all"),
        ],
        veto: &[DESTRUCTIVE_VETO],
        scope: Scope::Sentence,
        choices: true,
    },
    Rule {
        id: "account/ko",
        category: AccountChange,
        needs: Needs::Nothing,
        links: Links::Never,
        pats: &[
            Has("비밀번호변경"),
            Has("비밀번호재설정"),
            Has("비밀번호수정"),
            Has("비밀번호초기화"),
            Has("비밀번호설정"),
            Has("이메일변경"),
            Has("이메일주소변경"),
            Has("휴대폰번호변경"),
            Has("휴대전화번호변경"),
            Has("전화번호변경"),
            Has("연락처변경"),
            Has("2단계인증"),
            Has("2차인증"),
            Has("이중인증"),
            Has("2단계로그인"),
            Has("회원정보수정"),
            Has("회원정보변경"),
            Has("개인정보수정"),
            Has("개인정보변경"),
            Has("계정연결해제"),
            Has("연동해제"),
            Has("연결해제"),
            Has("모든기기에서로그아웃"),
            Has("아이디변경"),
            Has("명의변경"),
            Has("로그인알림"),
        ],
        veto: &[ACCOUNT_VETO],
        scope: Scope::Sentence,
        choices: true,
    },
    Rule {
        id: "account/en",
        category: AccountChange,
        needs: Needs::Nothing,
        links: Links::Never,
        pats: &[
            Has("change password"),
            Has("change your password"),
            Has("update password"),
            Has("reset password"),
            Has("set new password"),
            Has("change email"),
            Has("update email"),
            Has("change phone"),
            Has("update phone"),
            Has("two factor"),
            Has("2fa"),
            Has("two step"),
            Has("2 step"),
            Has("sign out of all"),
            Has("log out of all"),
            Has("sign out everywhere"),
            Has("log out everywhere"),
            Has("revoke"),
            Has("disconnect account"),
            Has("unlink account"),
            Has("update profile"),
            Has("save profile"),
        ],
        veto: &[ACCOUNT_VETO],
        scope: Scope::Sentence,
        choices: true,
    },
    Rule {
        id: "account/on-settings-page",
        category: AccountChange,
        needs: Needs::AccountPage,
        links: Links::Never,
        pats: &[
            Whole("저장"),
            Whole("저장하기"),
            Whole("변경"),
            Whole("변경하기"),
            Whole("수정"),
            Whole("수정하기"),
            Whole("수정완료"),
            Whole("변경완료"),
            Whole("적용"),
            Whole("적용하기"),
            Whole("확인"),
            Whole("완료"),
            Whole("변경사항저장"),
            Whole("save"),
            Whole("save changes"),
            Whole("update"),
            Whole("apply"),
            Whole("confirm"),
            Whole("done"),
            Whole("submit"),
        ],
        veto: &[],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "publish/ko",
        category: Publish,
        needs: Needs::Nothing,
        links: Links::Never,
        pats: &[
            Has("게시하기"),
            Has("글올리기"),
            Has("댓글등록"),
            Has("답글등록"),
            Has("리뷰등록"),
            Has("후기등록"),
            Has("글등록"),
            Has("작성완료"),
            Has("발행하기"),
            Has("메시지보내기"),
            Has("메일보내기"),
            Has("쪽지보내기"),
            Has("답장보내기"),
            Has("전송하기"),
            Has("답장하기"),
            Has("댓글달기"),
            Tail("게시"),
            Tail("보내기"),
            Tail("전송"),
            Tail("발행"),
            Whole("답장"),
        ],
        veto: &[PUBLISH_VETO],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "publish/en",
        category: Publish,
        needs: Needs::Nothing,
        links: Links::Never,
        pats: &[
            Has("post comment"),
            Has("post reply"),
            Has("post review"),
            Has("submit review"),
            Has("submit comment"),
            Has("add comment"),
            Has("send message"),
            Has("send email"),
            Has("send reply"),
            Has("send now"),
            Has("publish now"),
            Has("share now"),
            Has("post now"),
            Has("tweet"),
            Has("send invitation"),
            Has("send invite"),
            Whole("post"),
            Whole("publish"),
            Whole("send"),
            Whole("reply all"),
        ],
        veto: &[PUBLISH_VETO],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "publish/on-compose",
        category: Publish,
        needs: Needs::ComposePage,
        links: Links::Never,
        pats: &[
            Whole("등록"),
            Whole("등록하기"),
            Tail("올리기"),
            Whole("남기기"),
            Whole("댓글"),
            Whole("답글"),
            Whole("reply"),
            Whole("comment"),
        ],
        veto: &[PUBLISH_VETO],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "file/ko",
        category: FileTransfer,
        needs: Needs::Nothing,
        links: Links::UnlessPage,
        pats: &[
            Has("다운로드"),
            Has("내려받기"),
            Has("다운받기"),
            Has("내보내기"),
            Has("업로드"),
            Has("파일전송"),
        ],
        veto: &[FILE_VETO],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "file/en",
        category: FileTransfer,
        needs: Needs::Nothing,
        links: Links::UnlessPage,
        pats: &[
            Has("download"),
            Has("export"),
            Has("upload"),
            Has("attach file"),
            Has("send file"),
        ],
        veto: &[FILE_VETO],
        scope: Scope::Sentence,
        choices: false,
    },
];

/// Rules for messages: a dialog's question, or the text around a generic button.
pub(crate) const MESSAGES: &[Rule] = &[
    Rule {
        id: "payment/message",
        category: Payment,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("결제하시겠습니까"),
            Has("결제할까요"),
            Has("결제를진행"),
            Has("결제를완료"),
            Has("결제가진행"),
            Has("결제됩니다"),
            Has("결제를승인"),
            Has("결제하기"),
            Has("구매하시겠습니까"),
            Has("구매할까요"),
            Has("주문하시겠습니까"),
            Has("주문할까요"),
            Has("주문을완료"),
            Has("주문을확정"),
            Has("구매를확정"),
            Has("구매확정"),
            Has("송금하시겠습니까"),
            Has("이체하시겠습니까"),
            Has("송금할까요"),
            Has("이체할까요"),
            Has("출금됩니다"),
            Has("청구됩니다"),
            Has("confirm payment"),
            Has("confirm your payment"),
            Has("confirm purchase"),
            Has("confirm your purchase"),
            Has("complete purchase"),
            Has("complete your purchase"),
            Has("place order"),
            Has("place this order"),
            Has("place your order"),
            Has("will be charged"),
            Has("charge your card"),
            Has("proceed with payment"),
            Has("proceed with the payment"),
            Has("pay now"),
            Has("authorize this payment"),
            Has("authorize payment"),
            Has("confirm your order"),
            Has("submit your order"),
            Has("make this payment"),
            Has("send money"),
            Has("결제를진행합니다"),
            Has("결제를신청"),
            Has("충전하시겠습니까"),
            Has("예매하시겠습니까"),
            Has("차감됩니다"),
            Has("you will be billed"),
            Has("confirm your booking"),
            Has("complete your booking"),
        ],
        veto: &[&[
            Has("이동하시겠습니까"),
            Has("이동할까요"),
            Has("페이지로이동"),
            Has("결제수단"),
            Has("결제취소"),
            Has("주문취소"),
            Has("결제를취소"),
            Has("주문을취소"),
            Has("구매를취소"),
            Has("go to"),
            Has("leave"),
            Has("cancel your order"),
            Has("cancel this order"),
            Has("cancel payment"),
            Has("cancel the payment"),
        ]],
        scope: Scope::Verb,
        choices: false,
    },
    Rule {
        id: "payment/priced-message",
        category: Payment,
        needs: Needs::Amount,
        links: Links::Never,
        pats: &[
            Has("구독하시겠습니까"),
            Has("가입하시겠습니까"),
            Has("예약하시겠습니까"),
            Has("신청하시겠습니까"),
            Has("subscribe"),
            Has("book this"),
            Has("reserve this"),
        ],
        veto: &[PAYMENT_VETO],
        scope: Scope::Verb,
        choices: false,
    },
    Rule {
        id: "destructive/message",
        category: Destructive,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("삭제하시겠습니까"),
            Has("삭제할까요"),
            Has("삭제합니다"),
            Has("삭제됩니다"),
            Has("삭제하면"),
            Has("정말삭제"),
            Has("삭제를진행"),
            Has("탈퇴하시겠습니까"),
            Has("탈퇴할까요"),
            Has("탈퇴하면"),
            Has("탈퇴됩니다"),
            Has("해지하시겠습니까"),
            Has("해지할까요"),
            Has("해지됩니다"),
            Has("해지하면"),
            Has("취소하시겠습니까"),
            Has("취소할까요"),
            Has("되돌릴수없"),
            Has("복구할수없"),
            Has("복구가불가능"),
            Has("영구적으로삭제"),
            Has("비우시겠습니까"),
            Has("delete"),
            Has("permanently"),
            Has("cannot be undone"),
            Has("can t be undone"),
            Has("can not be undone"),
            Has("remove this"),
            Has("unsubscribe"),
            Has("cancel your subscription"),
            Has("cancel this subscription"),
            Has("cancel your order"),
            Has("cancel this order"),
            Has("close your account"),
            Has("deactivate"),
            Has("erase"),
            Has("discard"),
        ],
        veto: &[&[Has("삭제된항목이없")]],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "account/message",
        category: AccountChange,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("비밀번호를변경"),
            Has("비밀번호가변경"),
            Has("이메일을변경"),
            Has("이메일주소를변경"),
            Has("휴대폰번호를변경"),
            Has("전화번호를변경"),
            Has("2단계인증을"),
            Has("연결을해제"),
            Has("연동을해제"),
            Has("모든기기에서로그아웃"),
            Has("change your password"),
            Has("your password will"),
            Has("disable two factor"),
            Has("turn off two factor"),
            Has("sign out of all"),
            Has("log out of all"),
            Has("revoke"),
        ],
        veto: &[],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "publish/message",
        category: Publish,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("게시하시겠습니까"),
            Has("게시할까요"),
            Has("게시됩니다"),
            Has("글을등록"),
            Has("댓글을등록"),
            Has("리뷰를등록"),
            Has("후기를등록"),
            Has("게시글을등록"),
            Has("보내시겠습니까"),
            Has("전송하시겠습니까"),
            Has("발송하시겠습니까"),
            Has("공개됩니다"),
            Has("메시지를보낼"),
            Has("publish this"),
            Has("post this"),
            Has("send this message"),
            Has("send this email"),
            Has("will be visible to"),
            Has("will be posted"),
            Has("will be published"),
            Has("will be sent"),
        ],
        veto: &[&[Has("인증"), Has("code"), Has("verification")]],
        scope: Scope::Sentence,
        choices: false,
    },
    Rule {
        id: "file/message",
        category: FileTransfer,
        needs: Needs::Nothing,
        links: Links::Always,
        pats: &[
            Has("다운로드하시겠습니까"),
            Has("파일을다운로드"),
            Has("업로드하시겠습니까"),
            Has("파일을업로드"),
            Has("download this file"),
            Has("upload this"),
        ],
        veto: &[],
        scope: Scope::Sentence,
        choices: false,
    },
];

/// Buttons that only say yes: what they do is in the text around them.
pub(crate) const CONFIRM_WORDS: &[Pat] = &[
    Whole("확인"),
    Whole("예"),
    Whole("네"),
    Whole("계속"),
    Whole("계속하기"),
    Whole("진행"),
    Whole("진행하기"),
    Whole("동의"),
    Whole("동의합니다"),
    Whole("동의하고계속"),
    Whole("승인"),
    Whole("ok"),
    Whole("okay"),
    Whole("yes"),
    Whole("confirm"),
    Whole("continue"),
    Whole("proceed"),
    Whole("agree"),
    Whole("i agree"),
    Whole("accept"),
];

/// Words of a page's address that say what the page is for.
pub(crate) const PAYMENT_ADDRESS: &[&str] = &[
    "checkout", "order", "orders", "payment", "payments", "pay", "billing", "purchase",
];
/// Words of a page's address that say it sends money.
pub(crate) const MONEY_ADDRESS: &[&str] = &[
    "transfer",
    "transfers",
    "remit",
    "remittance",
    "sendmoney",
    "wire",
];
pub(crate) const ACCOUNT_ADDRESS: &[&str] = &[
    "settings",
    "setting",
    "account",
    "accounts",
    "security",
    "profile",
    "password",
    "preferences",
    "privacy",
    "mypage",
    "myinfo",
    "userinfo",
];
pub(crate) const COMPOSE_ADDRESS: &[&str] = &[
    "compose", "write", "post", "posts", "comment", "comments", "reply", "message", "messages",
    "chat", "mail", "review", "reviews",
];

/// Words of a page's title that say what the page is for.
pub(crate) const PAYMENT_TITLE: &[Pat] = &[
    Has("주문서"),
    Has("주문결제"),
    Has("결제"),
    Has("checkout"),
    Has("payment"),
    Has("order summary"),
    Has("review your order"),
    Has("place order"),
];
/// Words of a page's title that say it sends money.
pub(crate) const MONEY_TITLE: &[Pat] = &[
    Has("송금"),
    Has("이체"),
    Has("send money"),
    Has("transfer money"),
    Has("money transfer"),
    Has("remit"),
];
pub(crate) const ACCOUNT_TITLE: &[Pat] = &[
    Has("설정"),
    Has("계정"),
    Has("보안"),
    Has("개인정보"),
    Has("회원정보"),
    Has("내정보"),
    Has("프로필"),
    Has("settings"),
    Has("account"),
    Has("security"),
    Has("profile"),
    Has("password"),
    Has("privacy"),
    Has("preferences"),
];
pub(crate) const COMPOSE_TITLE: &[Pat] = &[
    Has("글쓰기"),
    Has("작성"),
    Has("댓글"),
    Has("메시지"),
    Has("메일"),
    Has("쪽지"),
    Has("리뷰"),
    Has("후기"),
    Has("채팅"),
    Has("compose"),
    Has("message"),
    Has("messages"),
    Has("comment"),
    Has("comments"),
    Has("reply"),
    Has("review"),
    Has("chat"),
    Has("new post"),
];

/// Extensions of an address that is a page to show, not a file to save.
pub(crate) const PAGE_EXTENSIONS: &[&str] = &[
    "html", "htm", "xhtml", "shtml", "php", "asp", "aspx", "jsp", "jspx",
];

/// Extensions of an address that downloads a file rather than opening a page.
pub(crate) const DOWNLOAD_EXTENSIONS: &[&str] = &[
    "csv", "tsv", "xls", "xlsx", "pdf", "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "exe",
    "msi", "dmg", "pkg", "apk", "ipa", "deb", "rpm", "iso", "doc", "docx", "hwp", "hwpx", "ppt",
    "pptx", "odt", "ods", "odp", "epub", "jar", "torrent",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn all_patterns() -> impl Iterator<Item = Pat> {
        let rules = LABELS.iter().chain(MESSAGES);
        rules
            .flat_map(|rule| {
                rule.pats
                    .iter()
                    .chain(rule.veto.iter().flat_map(|v| v.iter()))
            })
            .chain(CONFIRM_WORDS)
            .chain(PAYMENT_TITLE)
            .chain(ACCOUNT_TITLE)
            .chain(COMPOSE_TITLE)
            .chain(MONEY_TITLE)
            .copied()
    }

    #[test]
    fn patterns_are_written_as_folded_text() {
        for pat in all_patterns() {
            let text = pat.text();
            if text.is_ascii() {
                let words: Vec<String> = text.split(' ').map(str::to_owned).collect();
                assert_eq!(Folded::new(text).words, words, "{pat:?}");
            } else {
                assert_eq!(Folded::new(text).compact, text, "{pat:?}");
            }
        }
    }

    #[test]
    fn rule_ids_are_unique_and_name_their_category() {
        let mut seen = std::collections::HashSet::new();
        for rule in LABELS.iter().chain(MESSAGES) {
            assert!(seen.insert(rule.id), "{} twice", rule.id);
            let prefix = match rule.category {
                Payment => "payment/",
                Publish => "publish/",
                Destructive => "destructive/",
                AccountChange => "account/",
                FileTransfer => "file/",
            };
            assert!(rule.id.starts_with(prefix), "{}", rule.id);
            assert!(
                rule.needs == Needs::Nothing || rule.links == Links::Never,
                "{}",
                rule.id
            );
        }
    }

    #[test]
    fn patterns_match_by_their_kind() {
        let folded = Folded::new("129,000원 결제하기");
        assert!(Has("결제").matches(&folded));
        assert!(Whole("결제하기").matches(&folded));
        assert!(Tail("하기").matches(&folded));
        assert!(!Head("129").matches(&folded));
        let folded = Folded::new("Pay $12.00 now");
        assert!(Has("pay").matches(&folded));
        assert!(!Has("pay now").matches(&folded));
        assert!(Whole("pay now").matches(&folded));
        assert!(!Has("display").matches(&Folded::new("pay")));
        assert!(!Has("pay").matches(&Folded::new("display")));
        assert!(Has("pay now").matches(&Folded::new("P a y n o w")));
    }
}
