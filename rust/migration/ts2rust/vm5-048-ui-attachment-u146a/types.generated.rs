// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/client/ui-attachment/src/AttachmentRail.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AttachmentRailItem {
    pub id: String,
}


// source: packages/client/ui-attachment/src/AttachmentRail.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AttachmentRailLabels {
    pub group: String,
    #[serde(rename = "scrollLeft")]
    pub scroll_left: String,
    #[serde(rename = "scrollRight")]
    pub scroll_right: String,
}


// source: packages/client/ui-attachment/src/DropOverlay.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DropOverlayLabels {
    pub title: String,
    pub desc: Option<String>,
}


// source: packages/client/ui-attachment/src/FileCard.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FileCardLabels {
    pub label: String,
    pub remove: String,
    pub uploading: String,
    pub failed: String,
    pub retry: String,
}


// source: packages/client/ui-attachment/src/FileCard.tsx
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum FileCardState {
    #[serde(rename = "uploading")]
    Uploading,
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "error")]
    Error,
}


// source: packages/client/ui-attachment/src/MessageImage.tsx
pub type ImageLoader = AttachmentImageAttachmentRefPromise;


// source: packages/client/ui-attachment/src/MessageImage.tsx
pub type MessageImageSpec = ReadonlyAttachmentImageAttachmentRefPresentationOnlyNameForTheThumbnailAndLightboxLoadingUsesTheOriginalReferenceReadonlyLabelStringReadonlyPreviewReadonlyUrlStringReadonlyNameStringReadonlyWidthNumberReadonlyHeightNumber;


// source: packages/client/ui-attachment/src/client/ComposerAttachments.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ComposerRailItem {
    pub attachment: ComposerAttachment,
}


// source: packages/client/ui-attachment/src/client/ComposerAttachments.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ComposerAttachmentsInjected {
    #[serde(rename = "readFileDrag")]
    pub read_file_drag: Option<TransferDataTransferFile>,
}


// source: packages/client/ui-attachment/src/client/ComposerAttachments.tsx
pub type ComposerAttachmentsInput = Pick;


// source: packages/client/ui-attachment/src/client/MessageImages.tsx
pub type MessageImagesProps = MessageImagesOwnerPropsPropsRenderFactories;


// source: packages/client/ui-attachment/src/client/index.ts
pub type MessageImagesInjected = SlotFactoryMapConversationImagesContentInject;
