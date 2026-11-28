# Migration unit u007a — desktop authentication

Native Rust implementation of Desktop's private credential verifier: exactly
one well-formed 43-character base64url `dsh-desktop-session` cookie, duplicate
rejection, ASCII constant-time comparison, and no cookie persistence. The
connection owner maps success to its owner principal peer.
