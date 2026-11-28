# Filesystem observation policy adapter

Allocate one `Observations` per live session. Record authoritative presence or absence by canonical target key, including committed mutation outcomes. Forward write, edit and delete guards to the provider; the provider performs the atomic version check. No observation state is persisted or shared between sessions.
