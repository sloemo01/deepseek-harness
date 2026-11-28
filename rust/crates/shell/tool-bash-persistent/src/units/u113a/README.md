# Persistent Bash tool

Expose this `bash` definition instead of foreground Bash for an agent that uses a persistent shell. The composition root supplies the agent's registered terminal owner and a shell PTY backend. Create one tool per owner, pass the owner workspace as the initial working directory, and call `dispose` on tool removal or retire the terminal owner. Each command runs on the same PTY until reset. The native card projection carries the raw command as its title.
