//! The round trip of the public translation interface.
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

use greybox_core::{Conflict, ConflictKind, Lexicon, LexiconError, TermSpec};
use proptest::prelude::*;

fn spec(real: &str, alias: &str) -> TermSpec {
    TermSpec { real: real.into(), alias: alias.into(), exact: false }
}

fn lexicon() -> Lexicon {
    Lexicon::compile(&[spec("Quxon", "Muxon"), spec("Acme Cloud", "North Peak")]).unwrap()
}

#[test]
fn translates_identifiers_domains_and_prose() {
    let real =
        "import com.quxon.app; const QUXON_KEY = quxonClient(AcmeCloud); // Quxon, acme-cloud";
    let shown =
        "import com.muxon.app; const MUXON_KEY = muxonClient(NorthPeak); // Muxon, north-peak";
    assert_eq!(lexicon().disguise(real), shown);
    assert_eq!(lexicon().restore(shown), real);
    assert_eq!(lexicon().audit(real), Vec::new());
}

#[test]
fn reports_an_alias_that_is_already_there() {
    let conflicts = lexicon().audit("one\nfor Muxon\n");
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].line, 2);
    assert_eq!(conflicts[0].kind, ConflictKind::AliasPresent("Muxon".into()));
}

#[test]
fn reports_a_spelling_that_is_not_covered() {
    let conflicts = lexicon().audit("QuXon");
    assert_eq!(conflicts[0].kind, ConflictKind::Uncovered("QuXon".into()));
}

#[test]
fn names_the_terms_that_collide() {
    let lexicon =
        Lexicon::compile(&[spec("Acme", "Nor"), spec("Rocket", "Norvik"), spec("Cloud", "Vik")])
            .unwrap();
    let beside = Lexicon::compile(&[spec("Acme", "Nor"), spec("Rocket", "Norvik")]).unwrap();
    let collision = |line, text: &str, shown: &str, alias: &str, real: &str| Conflict {
        line,
        kind: ConflictKind::Collision {
            text: text.into(),
            shown: shown.into(),
            alias: alias.into(),
            real: real.into(),
        },
    };
    // With the text beside it. Correct places in between do not count.
    assert_eq!(
        beside.audit("Acme, Rocket\nan Acmevik é Acme\nacmevik"),
        [
            collision(2, "Acmevik", "Norvik", "Norvik", "Rocket"),
            collision(3, "acmevik", "norvik", "norvik", "rocket"),
        ]
    );
    // Formed by two terms.
    assert_eq!(
        lexicon.audit("Cloud Acme\nacmecloud"),
        [collision(2, "acmecloud", "norvik", "norvik", "rocket")]
    );
    // Beside an alias that is already there.
    assert_eq!(beside.audit("Acmevik\nNorvik").len(), 2);
}

#[test]
fn an_extra_entry_covers_an_unusual_spelling() {
    let lexicon = Lexicon::compile(&[spec("Quxon", "Muxon"), spec("QuXon", "MuXon")]).unwrap();
    assert_eq!(lexicon.audit("QuXon quxon Quxon"), Vec::new());
}

#[test]
fn an_exact_term_leaves_similar_words_alone() {
    let exact = |real: &str, alias: &str| TermSpec { exact: true, ..spec(real, alias) };
    let lexicon =
        Lexicon::compile(&[spec("Quxon", "Muxon"), exact("dsn_", "mzn_"), exact("--ds-", "--mz-")])
            .unwrap();
    let real = "token dsn_1, var(--ds-red), DSN_URL, dsn";
    assert_eq!(lexicon.disguise(real), "token mzn_1, var(--mz-red), DSN_URL, dsn");
    assert_eq!(lexicon.audit(real), Vec::new());
}

#[test]
fn other_spellings_of_an_exact_term_are_pointed_out() {
    let terms = [TermSpec { exact: true, ..spec("dsn-", "mzn-") }];
    let lexicon = Lexicon::compile(&terms).unwrap();
    let found = |line, text: &str| (line, text.to_owned());
    assert_eq!(
        lexicon.near_reals("dsn-a\ntest_dsn_b DSN_C\nwords dsn. adsn_x"),
        [found(2, "_dsn_"), found(2, "DSN_")]
    );
    assert_eq!(lexicon.near_aliases("dsn-a test_mzn_plan"), [found(1, "_mzn_")]);
}

#[test]
fn a_term_that_continues_as_a_word_is_pointed_out() {
    let lexicon = Lexicon::compile(&[spec("Quxon", "North")]).unwrap();
    let written = lexicon.restore("the northern border, northClient, north_x");
    assert_eq!(written, "the quxonern border, quxonClient, quxon_x");
    assert_eq!(lexicon.embedded_reals(&written), [(1, "quxonern".to_owned())]);
}

#[test]
fn finds_terms_inside_binary_data() {
    let wide: Vec<u8> = "xQUXONx".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(lexicon().find_real(&wide).is_some());
    assert!(lexicon().find_real(b"\0\x01qUxOn\0").is_some());
    assert!(lexicon().find_real(b"\0\x01muxon\0").is_none());
}

#[test]
fn names_all_contradicting_terms() {
    let terms = [
        spec("Quxon", "Box"),
        spec("Acme", "box"),
        spec("art", "Partner"),
        spec("a", "Crate"),
        spec("Acme", "Tin"),
        spec("Good", "Fine"),
    ];
    let shared = LexiconError::SharedAlias {
        first: "Quxon".into(),
        second: "Acme".into(),
        alias: "box".into(),
    };
    let revealing = LexiconError::AliasRevealsReal { alias: "Partner".into(), real: "art".into() };
    assert_eq!(
        Lexicon::compile(&terms).unwrap_err(),
        [
            LexiconError::Unusable("a".into()),
            LexiconError::Repeated("Acme".into()),
            shared,
            revealing
        ]
    );
    let sound = Lexicon::sound(&terms);
    assert_eq!(sound, [spec("Quxon", "Box"), spec("Acme", "Tin"), spec("Good", "Fine")]);
    assert!(Lexicon::compile(&sound).is_ok());
}

proptest! {
    #[test]
    fn accepted_texts_survive_the_round_trip(
        parts in prop::collection::vec(
            prop_oneof![
                Just("Quxon".to_owned()), Just("quxon".to_owned()), Just("QUXON".to_owned()),
                Just("acme-cloud".to_owned()), Just("acmeCloud".to_owned()), Just("My".to_owned()),
                Just("son".to_owned()), Just("my".to_owned()), Just("North".to_owned()), Just("Peak".to_owned()),
                "[ -~\n]{0,6}", "\\PC{0,4}",
            ],
            0..12,
        )
    ) {
        let text = parts.concat();
        // Side by side, "son" and "my" form the alias of "zed".
        let lexicon = Lexicon::compile(&[
            spec("Quxon", "Muxon"),
            spec("Acme Cloud", "North Peak"),
            spec("Son", "Nor"),
            spec("My", "Th"),
            spec("Zed", "North"),
        ])
        .unwrap();
        if lexicon.audit(&text).is_empty() {
            let shown = lexicon.disguise(&text);
            prop_assert_eq!(lexicon.restore(&shown), text);
            prop_assert!(!shown.to_ascii_lowercase().contains("quxon"));
        }
    }
}
