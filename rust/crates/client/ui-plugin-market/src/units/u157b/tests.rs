//! Unit tests of the PluginDetailSection port: the oracle's
//! `detailDocumentState` mapping, the market specialization, the kickoff
//! decision, the copy assembly, and the image admission rule, mirroring
//! `plugin-detail.client.spec.tsx` and the `DetailDocument` contract.

use std::rc::Rc;

use super::detail_section::{
    DetailDocumentRead, DetailDocumentState, detail_copy, detail_document_state,
    market_document_state, market_read, resolve_image_destination, should_load,
};
use crate::units::u157a::{
    model::{PluginDetail, PluginDetailOrigin},
    store::{DetailFailureKind, DetailState},
};

fn found() -> DetailState {
    DetailState::Ready(PluginDetail::Found {
        origin: PluginDetailOrigin::Readme,
        markdown: "# Alpha".to_owned(),
        document: "doc".to_owned(),
    })
}

#[test]
fn maps_owner_reads_exactly_as_detail_document_state() {
    // `undefined` and `loading` both show loading.
    assert_eq!(detail_document_state(None), DetailDocumentState::Loading);
    assert_eq!(
        detail_document_state(Some(&DetailDocumentRead::Loading)),
        DetailDocumentState::Loading
    );
    // `ready` without a document shows none; with one, the document.
    assert_eq!(
        detail_document_state(Some(&DetailDocumentRead::Ready { markdown: None })),
        DetailDocumentState::None
    );
    assert_eq!(
        detail_document_state(Some(&DetailDocumentRead::Ready {
            markdown: Some("body".to_owned())
        })),
        DetailDocumentState::Found {
            markdown: "body".to_owned()
        }
    );
    // `error` passes its message through.
    assert_eq!(
        detail_document_state(Some(&DetailDocumentRead::Error {
            message: "nope".to_owned()
        })),
        DetailDocumentState::Error {
            message: "nope".to_owned()
        }
    );
}

#[test]
fn market_read_localizes_every_failure_kind() {
    // Oracle spec: each failure renders its dictionary copy in the alert.
    let cases: &[(DetailFailureKind, &str)] = &[
        (DetailFailureKind::TooLarge, "detailTooLarge"),
        (DetailFailureKind::Network, "detailNetwork"),
        (DetailFailureKind::Denied, "detailDenied"),
        (DetailFailureKind::GitUnavailable, "detailGitUnavailable"),
        (DetailFailureKind::Invalid, "detailInvalid"),
        (DetailFailureKind::Other, "detailFailed"),
    ];
    for (kind, key) in cases {
        let DetailDocumentRead::Error { message } =
            market_read(Some(&DetailState::Error(*kind)), "en")
        else {
            panic!("error reads map to error messages");
        };
        assert_eq!(
            message,
            crate::units::u157a::locales::message("en", key, &[]),
            "{key}"
        );
    }
}

#[test]
fn market_read_carries_found_markdown_and_none() {
    assert_eq!(
        market_read(Some(&found()), "en"),
        DetailDocumentRead::Ready {
            markdown: Some("# Alpha".to_owned())
        }
    );
    assert_eq!(
        market_read(Some(&DetailState::Ready(PluginDetail::None)), "en"),
        DetailDocumentRead::Ready { markdown: None }
    );
    assert_eq!(
        market_document_state(Some(&DetailState::Ready(PluginDetail::None)), "en"),
        DetailDocumentState::None,
        "a version without a document renders nothing"
    );
    assert_eq!(
        market_document_state(Some(&DetailState::Loading), "en"),
        DetailDocumentState::Loading
    );
    assert_eq!(
        market_document_state(None, "en"),
        DetailDocumentState::Loading,
        "a missing read shows loading while the section restarts it"
    );
}

#[test]
fn forgotten_reads_restart_and_settled_ones_do_not() {
    // Oracle spec: a read the controller forgot starts again; a settled one
    // does not.
    assert!(should_load(None));
    for state in [
        DetailState::Loading,
        found(),
        DetailState::Ready(PluginDetail::None),
        DetailState::Error(DetailFailureKind::Network),
    ] {
        assert!(!should_load(Some(&state)));
    }
}

#[test]
fn copy_assembles_the_nine_chrome_strings() {
    let copy = detail_copy("en");
    let locales = crate::units::u157a::locales::message;
    assert_eq!(copy.title, locales("en", "detailTitle", &[]));
    assert_eq!(copy.loading, locales("en", "detailLoading", &[]));
    assert_eq!(copy.retry, locales("en", "retry", &[]));
    assert_eq!(copy.markdown.footnotes, locales("en", "footnotes", &[]));
    // `copy` and the `codeBlock.*` keys are absent from the dictionaries, so
    // they resolve to their key text as the framework's `t` leaves unknown
    // keys untouched.
    assert_eq!(copy.markdown.copy_label, "copy");
    assert_eq!(copy.markdown.copied_label, "copied");
    assert_eq!(copy.markdown.code_label, "codeBlock.title");
    assert_eq!(copy.markdown.wrap_label, "codeBlock.wrap");
    assert_eq!(copy.markdown.unwrap_label, "codeBlock.unwrap");
}

#[test]
fn images_load_only_when_the_resolver_accepts_or_absolute_http() {
    // Oracle spec: the relative image resolves beside the document; absolute
    // HTTP(S) images load as-is; everything else stays out.
    let resolver: super::detail_section::ImageResolver = Rc::new(|destination: &str| {
        if destination.starts_with("img/") {
            Some(format!(
                "https://dsh.example/api/plugin-market/detail-file?document=doc&path={destination}"
            ))
        } else {
            // `detailImage` refuses absolute, protocol-relative, and fragment
            // destinations.
            None
        }
    });
    assert_eq!(
        resolve_image_destination(&resolver, "img/shot.png").as_deref(),
        Some("https://dsh.example/api/plugin-market/detail-file?document=doc&path=img/shot.png")
    );
    assert_eq!(
        resolve_image_destination(&resolver, "https://cdn.example/shot.png").as_deref(),
        Some("https://cdn.example/shot.png")
    );
    assert_eq!(
        resolve_image_destination(&resolver, "http://cdn.example/shot.png").as_deref(),
        Some("http://cdn.example/shot.png")
    );
    for refused in [
        "//cdn.example/shot.png",
        "#fragment",
        "data:image/png;base64,x",
        "ftp://x/y",
    ] {
        assert_eq!(
            resolve_image_destination(&resolver, refused),
            None,
            "{refused}"
        );
    }
}
