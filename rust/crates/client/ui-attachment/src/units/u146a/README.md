# Attachment intake

Own one surface per composer. Feed native file drags and in-app image drags separately; keep directories distinguished from empty files. A recognized drop is consumed even if the composer cannot accept it. Only the composer accepts an in-app image, and only external file drags show the overlay. Keep the selected preview tied to the current attachment list.

Mount `AttachmentView` as a composer rail or a message gallery. Supply thumbnail and original images from the authorized loader, and route `AttachmentEvent` retry and removal requests back to the conversation owner. The window owner forwards native drag events and uses the returned `Intake` to dispatch accepted uploads.
