//! TypeScript `icons/index.tsx` component exports as native GPUI icon constructors.
//!
//! The artwork itself is owned by `dsh-ui-prelude` (transcribed from `artwork.ts`).
//! These functions preserve the source module's exact named export surface,
//! including default sizes, aspect ratios, weights, and the apps-add compact variant.

#![allow(non_snake_case)]

use dsh_ui_prelude::{
    gpui::Hsla,
    icons::{Icon, IconWeight, icon},
};

/// Shared shield contour used by composite icons outside this module.
pub const SHIELD_OUTLINE_PATH: &str = "M6.80132 2.14853C7.70663 1.80917 8.70422 1.80919 9.60952 2.14859L14.1296 3.84317V7.11961C14.1296 11.6089 10.7615 13.5975 8.20543 14.5779C5.64931 13.5975 2.28052 11.6089 2.28052 7.11961V3.84317L6.80132 2.14853Z";

/// Props carried by every TypeScript icon component. `className` has no native
/// equivalent; callers apply layout classes/styles to their containing element.
#[derive(Clone, Copy, Debug, Default)]
pub struct IconProps {
    pub size: Option<f32>,
    pub color: Option<Hsla>,
}

impl IconProps {
    pub fn new(size: f32) -> Self {
        Self {
            size: Some(size),
            color: None,
        }
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
}

impl From<f32> for IconProps {
    fn from(size: f32) -> Self {
        Self::new(size)
    }
}

/// Construct one current-color product icon. An omitted size uses the glyph's
/// source-authored default; the prelude artwork applies the exact aspect box.
pub fn product_icon(glyph: &'static str, weight: IconWeight, props: IconProps) -> Icon {
    let mut result = icon(glyph).weight(weight);
    if let Some(size) = props.size {
        result = result.size(size);
    }
    if let Some(color) = props.color {
        result = result.color(color);
    }
    result
}

/// `layers-outline` `regular` product icon.
pub fn IconLayersOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("layers-outline", IconWeight::Regular, props.into())
}

/// `layers-outline` `medium` product icon.
pub fn IconLayersOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("layers-outline", IconWeight::Medium, props.into())
}

/// `new-chat-outline` `regular` product icon.
pub fn IconNewChatOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("new-chat-outline", IconWeight::Regular, props.into())
}

/// `new-chat-outline` `medium` product icon.
pub fn IconNewChatOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("new-chat-outline", IconWeight::Medium, props.into())
}

/// `search-outline` `regular` product icon.
pub fn IconSearchOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("search-outline", IconWeight::Regular, props.into())
}

/// `search-outline` `medium` product icon.
pub fn IconSearchOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("search-outline", IconWeight::Medium, props.into())
}

/// `eye-outline` `regular` product icon.
pub fn IconEyeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("eye-outline", IconWeight::Regular, props.into())
}

/// `eye-outline` `medium` product icon.
pub fn IconEyeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("eye-outline", IconWeight::Medium, props.into())
}

/// `eye-off-outline` `regular` product icon.
pub fn IconEyeOffOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("eye-off-outline", IconWeight::Regular, props.into())
}

/// `eye-off-outline` `medium` product icon.
pub fn IconEyeOffOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("eye-off-outline", IconWeight::Medium, props.into())
}

/// `globe-outline` `regular` product icon.
pub fn IconGlobeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("globe-outline", IconWeight::Regular, props.into())
}

/// `globe-outline` `medium` product icon.
pub fn IconGlobeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("globe-outline", IconWeight::Medium, props.into())
}

/// `settings-outline` `regular` product icon.
pub fn IconSettingsOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("settings-outline", IconWeight::Regular, props.into())
}

/// `settings-outline` `medium` product icon.
pub fn IconSettingsOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("settings-outline", IconWeight::Medium, props.into())
}

/// `panel-left-outline` `regular` product icon.
pub fn IconPanelLeftOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("panel-left-outline", IconWeight::Regular, props.into())
}

/// `panel-left-outline` `medium` product icon.
pub fn IconPanelLeftOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("panel-left-outline", IconWeight::Medium, props.into())
}

/// `ellipsis-outline` `regular` product icon.
pub fn IconEllipsisOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("ellipsis-outline", IconWeight::Regular, props.into())
}

/// `ellipsis-outline` `medium` product icon.
pub fn IconEllipsisOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("ellipsis-outline", IconWeight::Medium, props.into())
}

/// `plus-outline` `regular` product icon.
pub fn IconPlusOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("plus-outline", IconWeight::Regular, props.into())
}

/// `plus-outline` `medium` product icon.
pub fn IconPlusOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("plus-outline", IconWeight::Medium, props.into())
}

/// `check-outline` `regular` product icon.
pub fn IconCheckOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("check-outline", IconWeight::Regular, props.into())
}

/// `check-outline` `medium` product icon.
pub fn IconCheckOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("check-outline", IconWeight::Medium, props.into())
}

/// `mail-unread-outline` `regular` product icon.
pub fn IconMailUnreadOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("mail-unread-outline", IconWeight::Regular, props.into())
}

/// `mail-unread-outline` `medium` product icon.
pub fn IconMailUnreadOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("mail-unread-outline", IconWeight::Medium, props.into())
}

/// `mail-read-outline` `regular` product icon.
pub fn IconMailReadOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("mail-read-outline", IconWeight::Regular, props.into())
}

/// `mail-read-outline` `medium` product icon.
pub fn IconMailReadOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("mail-read-outline", IconWeight::Medium, props.into())
}

/// `branch-outline` `regular` product icon.
pub fn IconBranchOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("branch-outline", IconWeight::Regular, props.into())
}

/// `branch-outline` `medium` product icon.
pub fn IconBranchOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("branch-outline", IconWeight::Medium, props.into())
}

/// `chevron-down-outline` `regular` product icon.
pub fn IconChevronDownOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-down-outline", IconWeight::Regular, props.into())
}

/// `chevron-down-outline` `medium` product icon.
pub fn IconChevronDownOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-down-outline", IconWeight::Medium, props.into())
}

/// `chevron-left-outline` `regular` product icon.
pub fn IconChevronLeftOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-left-outline", IconWeight::Regular, props.into())
}

/// `chevron-left-outline` `medium` product icon.
pub fn IconChevronLeftOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-left-outline", IconWeight::Medium, props.into())
}

/// `chevron-right-outline` `regular` product icon.
pub fn IconChevronRightOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-right-outline", IconWeight::Regular, props.into())
}

/// `chevron-right-outline` `medium` product icon.
pub fn IconChevronRightOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-right-outline", IconWeight::Medium, props.into())
}

/// `triangle-right-fill` `regular` product icon.
pub fn IconTriangleRightFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("triangle-right-fill", IconWeight::Regular, props.into())
}

/// `triangle-right-fill` `medium` product icon.
pub fn IconTriangleRightFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("triangle-right-fill", IconWeight::Medium, props.into())
}

/// `chevron-up-outline` `regular` product icon.
pub fn IconChevronUpOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-up-outline", IconWeight::Regular, props.into())
}

/// `chevron-up-outline` `medium` product icon.
pub fn IconChevronUpOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("chevron-up-outline", IconWeight::Medium, props.into())
}

/// `close-outline` `regular` product icon.
pub fn IconCloseOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("close-outline", IconWeight::Regular, props.into())
}

/// `close-outline` `medium` product icon.
pub fn IconCloseOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("close-outline", IconWeight::Medium, props.into())
}

/// `close-fill` `regular` product icon.
pub fn IconCloseFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("close-fill", IconWeight::Regular, props.into())
}

/// `close-fill` `medium` product icon.
pub fn IconCloseFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("close-fill", IconWeight::Medium, props.into())
}

/// `close-circle-fill` `regular` product icon.
pub fn IconCloseCircleFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("close-circle-fill", IconWeight::Regular, props.into())
}

/// `close-circle-fill` `medium` product icon.
pub fn IconCloseCircleFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("close-circle-fill", IconWeight::Medium, props.into())
}

/// `copy-outline` `regular` product icon.
pub fn IconCopyOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("copy-outline", IconWeight::Regular, props.into())
}

/// `copy-outline` `medium` product icon.
pub fn IconCopyOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("copy-outline", IconWeight::Medium, props.into())
}

/// `refresh-outline` `regular` product icon.
pub fn IconRefreshOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("refresh-outline", IconWeight::Regular, props.into())
}

/// `refresh-outline` `medium` product icon.
pub fn IconRefreshOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("refresh-outline", IconWeight::Medium, props.into())
}

/// `like-outline` `regular` product icon.
pub fn IconLikeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("like-outline", IconWeight::Regular, props.into())
}

/// `like-outline` `medium` product icon.
pub fn IconLikeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("like-outline", IconWeight::Medium, props.into())
}

/// `like-fill` `regular` product icon.
pub fn IconLikeFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("like-fill", IconWeight::Regular, props.into())
}

/// `like-fill` `medium` product icon.
pub fn IconLikeFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("like-fill", IconWeight::Medium, props.into())
}

/// `dislike-outline` `regular` product icon.
pub fn IconDislikeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("dislike-outline", IconWeight::Regular, props.into())
}

/// `dislike-outline` `medium` product icon.
pub fn IconDislikeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("dislike-outline", IconWeight::Medium, props.into())
}

/// `dislike-fill` `regular` product icon.
pub fn IconDislikeFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("dislike-fill", IconWeight::Regular, props.into())
}

/// `dislike-fill` `medium` product icon.
pub fn IconDislikeFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("dislike-fill", IconWeight::Medium, props.into())
}

/// `share-outline` `regular` product icon.
pub fn IconShareOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("share-outline", IconWeight::Regular, props.into())
}

/// `share-outline` `medium` product icon.
pub fn IconShareOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("share-outline", IconWeight::Medium, props.into())
}

/// `deliver-doc` `regular` product icon.
pub fn IconDeliverDocRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("deliver-doc", IconWeight::Regular, props.into())
}

/// `deliver-doc` `medium` product icon.
pub fn IconDeliverDocMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("deliver-doc", IconWeight::Medium, props.into())
}

/// `edit-outline` `regular` product icon.
pub fn IconEditOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("edit-outline", IconWeight::Regular, props.into())
}

/// `edit-outline` `medium` product icon.
pub fn IconEditOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("edit-outline", IconWeight::Medium, props.into())
}

/// `think-outline` `regular` product icon.
pub fn IconThinkOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("think-outline", IconWeight::Regular, props.into())
}

/// `think-outline` `medium` product icon.
pub fn IconThinkOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("think-outline", IconWeight::Medium, props.into())
}

/// `agent-preset-outline` `regular` product icon.
pub fn IconAgentPresetOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("agent-preset-outline", IconWeight::Regular, props.into())
}

/// `agent-preset-outline` `medium` product icon.
pub fn IconAgentPresetOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("agent-preset-outline", IconWeight::Medium, props.into())
}

/// `browse-outline` `regular` product icon.
pub fn IconBrowseOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("browse-outline", IconWeight::Regular, props.into())
}

/// `browse-outline` `medium` product icon.
pub fn IconBrowseOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("browse-outline", IconWeight::Medium, props.into())
}

/// `context-injection-outline` `regular` product icon.
pub fn IconContextInjectionOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon(
        "context-injection-outline",
        IconWeight::Regular,
        props.into(),
    )
}

/// `context-injection-outline` `medium` product icon.
pub fn IconContextInjectionOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon(
        "context-injection-outline",
        IconWeight::Medium,
        props.into(),
    )
}

/// `link-outline` `regular` product icon.
pub fn IconLinkOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("link-outline", IconWeight::Regular, props.into())
}

/// `link-outline` `medium` product icon.
pub fn IconLinkOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("link-outline", IconWeight::Medium, props.into())
}

/// `right-up-outline` `regular` product icon.
pub fn IconRightUpOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("right-up-outline", IconWeight::Regular, props.into())
}

/// `right-up-outline` `medium` product icon.
pub fn IconRightUpOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("right-up-outline", IconWeight::Medium, props.into())
}

/// `enhance-outline` `regular` product icon.
pub fn IconEnhanceOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("enhance-outline", IconWeight::Regular, props.into())
}

/// `enhance-outline` `medium` product icon.
pub fn IconEnhanceOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("enhance-outline", IconWeight::Medium, props.into())
}

/// `trash-outline` `regular` product icon.
pub fn IconTrashOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("trash-outline", IconWeight::Regular, props.into())
}

/// `trash-outline` `medium` product icon.
pub fn IconTrashOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("trash-outline", IconWeight::Medium, props.into())
}

/// `warning-outline` `regular` product icon.
pub fn IconWarningOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("warning-outline", IconWeight::Regular, props.into())
}

/// `warning-outline` `medium` product icon.
pub fn IconWarningOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("warning-outline", IconWeight::Medium, props.into())
}

/// `check-circle-fill` `regular` product icon.
pub fn IconCheckCircleFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("check-circle-fill", IconWeight::Regular, props.into())
}

/// `check-circle-fill` `medium` product icon.
pub fn IconCheckCircleFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("check-circle-fill", IconWeight::Medium, props.into())
}

/// `warning-triangle-outline` `regular` product icon.
pub fn IconWarningTriangleOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon(
        "warning-triangle-outline",
        IconWeight::Regular,
        props.into(),
    )
}

/// `warning-triangle-outline` `medium` product icon.
pub fn IconWarningTriangleOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("warning-triangle-outline", IconWeight::Medium, props.into())
}

/// `user-outline` `regular` product icon.
pub fn IconUserOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("user-outline", IconWeight::Regular, props.into())
}

/// `user-outline` `medium` product icon.
pub fn IconUserOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("user-outline", IconWeight::Medium, props.into())
}

/// `users-outline` `regular` product icon.
pub fn IconUsersOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("users-outline", IconWeight::Regular, props.into())
}

/// `users-outline` `medium` product icon.
pub fn IconUsersOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("users-outline", IconWeight::Medium, props.into())
}

/// `paper-plane-outline` `regular` product icon.
pub fn IconPaperPlaneOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("paper-plane-outline", IconWeight::Regular, props.into())
}

/// `paper-plane-outline` `medium` product icon.
pub fn IconPaperPlaneOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("paper-plane-outline", IconWeight::Medium, props.into())
}

/// `stop-fill` `regular` product icon.
pub fn IconStopFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("stop-fill", IconWeight::Regular, props.into())
}

/// `stop-fill` `medium` product icon.
pub fn IconStopFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("stop-fill", IconWeight::Medium, props.into())
}

/// `paperclip-outline` `regular` product icon.
pub fn IconPaperclipOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("paperclip-outline", IconWeight::Regular, props.into())
}

/// `paperclip-outline` `medium` product icon.
pub fn IconPaperclipOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("paperclip-outline", IconWeight::Medium, props.into())
}

/// `loading-outline` `regular` product icon.
pub fn IconLoadingOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("loading-outline", IconWeight::Regular, props.into())
}

/// `loading-outline` `medium` product icon.
pub fn IconLoadingOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("loading-outline", IconWeight::Medium, props.into())
}

/// `download-outline` `regular` product icon.
pub fn IconDownloadOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("download-outline", IconWeight::Regular, props.into())
}

/// `download-outline` `medium` product icon.
pub fn IconDownloadOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("download-outline", IconWeight::Medium, props.into())
}

/// `upload-outline` `regular` product icon.
pub fn IconUploadOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("upload-outline", IconWeight::Regular, props.into())
}

/// `upload-outline` `medium` product icon.
pub fn IconUploadOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("upload-outline", IconWeight::Medium, props.into())
}

/// `play-outline` `regular` product icon.
pub fn IconPlayOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("play-outline", IconWeight::Regular, props.into())
}

/// `play-outline` `medium` product icon.
pub fn IconPlayOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("play-outline", IconWeight::Medium, props.into())
}

/// `pause-outline` `regular` product icon.
pub fn IconPauseOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("pause-outline", IconWeight::Regular, props.into())
}

/// `pause-outline` `medium` product icon.
pub fn IconPauseOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("pause-outline", IconWeight::Medium, props.into())
}

/// `fullscreen-outline` `regular` product icon.
pub fn IconFullscreenOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("fullscreen-outline", IconWeight::Regular, props.into())
}

/// `fullscreen-outline` `medium` product icon.
pub fn IconFullscreenOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("fullscreen-outline", IconWeight::Medium, props.into())
}

/// `code-outline` `regular` product icon.
pub fn IconCodeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("code-outline", IconWeight::Regular, props.into())
}

/// `code-outline` `medium` product icon.
pub fn IconCodeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("code-outline", IconWeight::Medium, props.into())
}

/// `cordis-plugin-outline` `regular` product icon.
pub fn IconCordisPluginOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("cordis-plugin-outline", IconWeight::Regular, props.into())
}

/// `cordis-plugin-outline` `medium` product icon.
pub fn IconCordisPluginOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("cordis-plugin-outline", IconWeight::Medium, props.into())
}

/// `api-outline` `regular` product icon.
pub fn IconApiOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("api-outline", IconWeight::Regular, props.into())
}

/// `api-outline` `medium` product icon.
pub fn IconApiOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("api-outline", IconWeight::Medium, props.into())
}

/// `personalization-outline` `regular` product icon.
pub fn IconPersonalizationOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("personalization-outline", IconWeight::Regular, props.into())
}

/// `personalization-outline` `medium` product icon.
pub fn IconPersonalizationOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("personalization-outline", IconWeight::Medium, props.into())
}

/// `project-add-outline` `regular` product icon.
pub fn IconProjectAddOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("project-add-outline", IconWeight::Regular, props.into())
}

/// `project-add-outline` `medium` product icon.
pub fn IconProjectAddOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("project-add-outline", IconWeight::Medium, props.into())
}

/// `folder-open-outline` `regular` product icon.
pub fn IconFolderOpenOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("folder-open-outline", IconWeight::Regular, props.into())
}

/// `folder-open-outline` `medium` product icon.
pub fn IconFolderOpenOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("folder-open-outline", IconWeight::Medium, props.into())
}

/// `folder-open` `regular` product icon.
pub fn IconFolderOpenRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("folder-open", IconWeight::Regular, props.into())
}

/// `folder-open` `medium` product icon.
pub fn IconFolderOpenMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("folder-open", IconWeight::Medium, props.into())
}

/// `folder-close` `regular` product icon.
pub fn IconFolderCloseRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("folder-close", IconWeight::Regular, props.into())
}

/// `folder-close` `medium` product icon.
pub fn IconFolderCloseMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("folder-close", IconWeight::Medium, props.into())
}

/// `tree-corner` `regular` product icon.
pub fn IconTreeCornerRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("tree-corner", IconWeight::Regular, props.into())
}

/// `tree-corner` `medium` product icon.
pub fn IconTreeCornerMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("tree-corner", IconWeight::Medium, props.into())
}

/// `light-outline` `regular` product icon.
pub fn IconLightOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("light-outline", IconWeight::Regular, props.into())
}

/// `light-outline` `medium` product icon.
pub fn IconLightOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("light-outline", IconWeight::Medium, props.into())
}

/// `dark-outline` `regular` product icon.
pub fn IconDarkOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("dark-outline", IconWeight::Regular, props.into())
}

/// `dark-outline` `medium` product icon.
pub fn IconDarkOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("dark-outline", IconWeight::Medium, props.into())
}

/// `followsystem-outline` `regular` product icon.
pub fn IconFollowsystemOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("followsystem-outline", IconWeight::Regular, props.into())
}

/// `followsystem-outline` `medium` product icon.
pub fn IconFollowsystemOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("followsystem-outline", IconWeight::Medium, props.into())
}

/// `data-outline` `regular` product icon.
pub fn IconDataOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("data-outline", IconWeight::Regular, props.into())
}

/// `data-outline` `medium` product icon.
pub fn IconDataOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("data-outline", IconWeight::Medium, props.into())
}

/// `database-outline` `regular` product icon.
pub fn IconDatabaseOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("database-outline", IconWeight::Regular, props.into())
}

/// `database-outline` `medium` product icon.
pub fn IconDatabaseOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("database-outline", IconWeight::Medium, props.into())
}

/// `clock-outline` `regular` product icon.
pub fn IconClockOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("clock-outline", IconWeight::Regular, props.into())
}

/// `clock-outline` `medium` product icon.
pub fn IconClockOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("clock-outline", IconWeight::Medium, props.into())
}

/// `gauge-outline` `regular` product icon.
pub fn IconGaugeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("gauge-outline", IconWeight::Regular, props.into())
}

/// `gauge-outline` `medium` product icon.
pub fn IconGaugeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("gauge-outline", IconWeight::Medium, props.into())
}

/// `send-outline` `regular` product icon.
pub fn IconSendOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("send-outline", IconWeight::Regular, props.into())
}

/// `send-outline` `medium` product icon.
pub fn IconSendOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("send-outline", IconWeight::Medium, props.into())
}

/// `queue-outline` `regular` product icon.
pub fn IconQueueOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("queue-outline", IconWeight::Regular, props.into())
}

/// `queue-outline` `medium` product icon.
pub fn IconQueueOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("queue-outline", IconWeight::Medium, props.into())
}

/// `checklist-outline` `regular` product icon.
pub fn IconChecklistOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("checklist-outline", IconWeight::Regular, props.into())
}

/// `checklist-outline` `medium` product icon.
pub fn IconChecklistOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("checklist-outline", IconWeight::Medium, props.into())
}

/// `list-pen-outline` `regular` product icon.
pub fn IconListPenOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("list-pen-outline", IconWeight::Regular, props.into())
}

/// `list-pen-outline` `medium` product icon.
pub fn IconListPenOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("list-pen-outline", IconWeight::Medium, props.into())
}

/// `files-diff-outline` `regular` product icon.
pub fn IconFilesDiffOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("files-diff-outline", IconWeight::Regular, props.into())
}

/// `files-diff-outline` `medium` product icon.
pub fn IconFilesDiffOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("files-diff-outline", IconWeight::Medium, props.into())
}

/// `goal-outline` `regular` product icon.
pub fn IconGoalOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("goal-outline", IconWeight::Regular, props.into())
}

/// `goal-outline` `medium` product icon.
pub fn IconGoalOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("goal-outline", IconWeight::Medium, props.into())
}

/// `sparkle` `regular` product icon.
pub fn IconSparkleRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("sparkle", IconWeight::Regular, props.into())
}

/// `sparkle` `medium` product icon.
pub fn IconSparkleMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("sparkle", IconWeight::Medium, props.into())
}

/// `inspect-outline` `regular` product icon.
pub fn IconInspectOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("inspect-outline", IconWeight::Regular, props.into())
}

/// `inspect-outline` `medium` product icon.
pub fn IconInspectOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("inspect-outline", IconWeight::Medium, props.into())
}

/// `skill-outline` `regular` product icon.
pub fn IconSkillOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("skill-outline", IconWeight::Regular, props.into())
}

/// `skill-outline` `medium` product icon.
pub fn IconSkillOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("skill-outline", IconWeight::Medium, props.into())
}

/// `question-outline` `regular` product icon.
pub fn IconQuestionOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("question-outline", IconWeight::Regular, props.into())
}

/// `question-outline` `medium` product icon.
pub fn IconQuestionOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("question-outline", IconWeight::Medium, props.into())
}

/// `info-outline` `regular` product icon.
pub fn IconInfoOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("info-outline", IconWeight::Regular, props.into())
}

/// `info-outline` `medium` product icon.
pub fn IconInfoOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("info-outline", IconWeight::Medium, props.into())
}

/// `plugin-pinwheel-outline` `regular` product icon.
pub fn IconPluginPinwheelOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("plugin-pinwheel-outline", IconWeight::Regular, props.into())
}

/// `plugin-pinwheel-outline` `medium` product icon.
pub fn IconPluginPinwheelOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("plugin-pinwheel-outline", IconWeight::Medium, props.into())
}

/// `alarm-clock-outline` `regular` product icon.
pub fn IconAlarmClockOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("alarm-clock-outline", IconWeight::Regular, props.into())
}

/// `alarm-clock-outline` `medium` product icon.
pub fn IconAlarmClockOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("alarm-clock-outline", IconWeight::Medium, props.into())
}

/// `archive-outline` `regular` product icon.
pub fn IconArchiveOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("archive-outline", IconWeight::Regular, props.into())
}

/// `archive-outline` `medium` product icon.
pub fn IconArchiveOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("archive-outline", IconWeight::Medium, props.into())
}

/// `wrap-lines-outline` `regular` product icon.
pub fn IconWrapLinesOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("wrap-lines-outline", IconWeight::Regular, props.into())
}

/// `wrap-lines-outline` `medium` product icon.
pub fn IconWrapLinesOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("wrap-lines-outline", IconWeight::Medium, props.into())
}

/// `nowrap-fill` `regular` product icon.
pub fn IconNowrapFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("nowrap-fill", IconWeight::Regular, props.into())
}

/// `nowrap-fill` `medium` product icon.
pub fn IconNowrapFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("nowrap-fill", IconWeight::Medium, props.into())
}

/// `wrap-fill` `regular` product icon.
pub fn IconWrapFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("wrap-fill", IconWeight::Regular, props.into())
}

/// `wrap-fill` `medium` product icon.
pub fn IconWrapFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("wrap-fill", IconWeight::Medium, props.into())
}

/// `compare-split-outline` `regular` product icon.
pub fn IconCompareSplitOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("compare-split-outline", IconWeight::Regular, props.into())
}

/// `compare-split-outline` `medium` product icon.
pub fn IconCompareSplitOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("compare-split-outline", IconWeight::Medium, props.into())
}

/// `plan-outline` `regular` product icon.
pub fn IconPlanOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("plan-outline", IconWeight::Regular, props.into())
}

/// `plan-outline` `medium` product icon.
pub fn IconPlanOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("plan-outline", IconWeight::Medium, props.into())
}

/// `compact-outline` `regular` product icon.
pub fn IconCompactOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("compact-outline", IconWeight::Regular, props.into())
}

/// `compact-outline` `medium` product icon.
pub fn IconCompactOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("compact-outline", IconWeight::Medium, props.into())
}

/// `shield-outline` `regular` product icon.
pub fn IconShieldOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("shield-outline", IconWeight::Regular, props.into())
}

/// `shield-outline` `medium` product icon.
pub fn IconShieldOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("shield-outline", IconWeight::Medium, props.into())
}

/// `check-circle-outline` `regular` product icon.
pub fn IconCheckCircleOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("check-circle-outline", IconWeight::Regular, props.into())
}

/// `check-circle-outline` `medium` product icon.
pub fn IconCheckCircleOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("check-circle-outline", IconWeight::Medium, props.into())
}

/// `unarchive-outline` `regular` product icon.
pub fn IconUnarchiveOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("unarchive-outline", IconWeight::Regular, props.into())
}

/// `unarchive-outline` `medium` product icon.
pub fn IconUnarchiveOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("unarchive-outline", IconWeight::Medium, props.into())
}

/// `pin-outline` `regular` product icon.
pub fn IconPinOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("pin-outline", IconWeight::Regular, props.into())
}

/// `pin-outline` `medium` product icon.
pub fn IconPinOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("pin-outline", IconWeight::Medium, props.into())
}

/// `pin-fill` `regular` product icon.
pub fn IconPinFillRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("pin-fill", IconWeight::Regular, props.into())
}

/// `pin-fill` `medium` product icon.
pub fn IconPinFillMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("pin-fill", IconWeight::Medium, props.into())
}

/// `flat-list-outline` `regular` product icon.
pub fn IconFlatListOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("flat-list-outline", IconWeight::Regular, props.into())
}

/// `flat-list-outline` `medium` product icon.
pub fn IconFlatListOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("flat-list-outline", IconWeight::Medium, props.into())
}

/// `workspace-tree-outline` `regular` product icon.
pub fn IconWorkspaceTreeOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("workspace-tree-outline", IconWeight::Regular, props.into())
}

/// `workspace-tree-outline` `medium` product icon.
pub fn IconWorkspaceTreeOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("workspace-tree-outline", IconWeight::Medium, props.into())
}

/// `chevrons-up-down-outline` `regular` product icon.
pub fn IconChevronsUpDownOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon(
        "chevrons-up-down-outline",
        IconWeight::Regular,
        props.into(),
    )
}

/// `chevrons-up-down-outline` `medium` product icon.
pub fn IconChevronsUpDownOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("chevrons-up-down-outline", IconWeight::Medium, props.into())
}

/// `drag-handle-outline` `regular` product icon.
pub fn IconDragHandleOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("drag-handle-outline", IconWeight::Regular, props.into())
}

/// `drag-handle-outline` `medium` product icon.
pub fn IconDragHandleOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("drag-handle-outline", IconWeight::Medium, props.into())
}

/// `archive-off-outline` `regular` product icon.
pub fn IconArchiveOffOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("archive-off-outline", IconWeight::Regular, props.into())
}

/// `archive-off-outline` `medium` product icon.
pub fn IconArchiveOffOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("archive-off-outline", IconWeight::Medium, props.into())
}

/// `archive-check-outline` `regular` product icon.
pub fn IconArchiveCheckOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("archive-check-outline", IconWeight::Regular, props.into())
}

/// `archive-check-outline` `medium` product icon.
pub fn IconArchiveCheckOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("archive-check-outline", IconWeight::Medium, props.into())
}

/// `sliders-two-outline` `regular` product icon.
pub fn IconSlidersTwoOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("sliders-two-outline", IconWeight::Regular, props.into())
}

/// `sliders-two-outline` `medium` product icon.
pub fn IconSlidersTwoOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("sliders-two-outline", IconWeight::Medium, props.into())
}

/// `microphone-outline` `regular` product icon.
pub fn IconMicrophoneOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("microphone-outline", IconWeight::Regular, props.into())
}

/// `microphone-outline` `medium` product icon.
pub fn IconMicrophoneOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("microphone-outline", IconWeight::Medium, props.into())
}

/// `save-outline` `regular` product icon.
pub fn IconSaveOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon("save-outline", IconWeight::Regular, props.into())
}

/// `save-outline` `medium` product icon.
pub fn IconSaveOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon("save-outline", IconWeight::Medium, props.into())
}

/// `remote-connection-outline` `regular` product icon.
pub fn IconRemoteConnectionOutlineRegular(props: impl Into<IconProps>) -> Icon {
    product_icon(
        "remote-connection-outline",
        IconWeight::Regular,
        props.into(),
    )
}

/// `remote-connection-outline` `medium` product icon.
pub fn IconRemoteConnectionOutlineMedium(props: impl Into<IconProps>) -> Icon {
    product_icon(
        "remote-connection-outline",
        IconWeight::Medium,
        props.into(),
    )
}

/// Props for the apps-add icon, including its compact tile geometry.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppsAddIconProps {
    pub size: Option<f32>,
    pub color: Option<Hsla>,
    pub compact: bool,
}

impl From<f32> for AppsAddIconProps {
    fn from(size: f32) -> Self {
        Self {
            size: Some(size),
            color: None,
            compact: false,
        }
    }
}

fn apps_add_icon(weight: IconWeight, props: AppsAddIconProps) -> Icon {
    let glyph = if props.compact {
        "apps-add-compact-outline"
    } else {
        "apps-add-outline"
    };
    product_icon(
        glyph,
        weight,
        IconProps {
            size: props.size,
            color: props.color,
        },
    )
}

/// Three entry tiles and an add mark with one-pixel strokes.
pub fn IconAppsAddOutlineRegular(props: impl Into<AppsAddIconProps>) -> Icon {
    apps_add_icon(IconWeight::Regular, props.into())
}

/// Three entry tiles and an add mark with 1.3px strokes.
pub fn IconAppsAddOutlineMedium(props: impl Into<AppsAddIconProps>) -> Icon {
    apps_add_icon(IconWeight::Medium, props.into())
}
