# Action-card placement and fallback

Project proposals from the displayed Session and hide the raw `action-card` Markdown fence. The chat adapter renders the selected card only beneath a completed closing answer. Own one fallback state per displayed Session and card frame, dispatch through the Session-bound Host action route, and treat only the Session projection as the durable decision. The body registry, localized card rendering, and settings form integration are not yet ported.
