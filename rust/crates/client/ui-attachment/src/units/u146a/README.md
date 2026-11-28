# Attachment intake

Own one surface per composer. Feed native file drags and in-app image drags separately; keep directories distinguished from empty files. A recognized drop is consumed even if the composer cannot accept it. Only the composer accepts an in-app image, and only external file drags show the overlay. Keep the selected preview tied to the current attachment list.

The conversation adapter owns platform event delivery, upload and retry actions, locale labels, the attachment rail and overlay, and the authorized image loader and gallery. This scope supplies routing and lifecycle state but does not mount those views.
