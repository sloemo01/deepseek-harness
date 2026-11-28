# Foreground bash adapter

`BashTool` accepts a shell executor selected by trusted composition and an explicit environment for that tool instance. Construct it with the sandboxed executor when policy requires confinement. Dispatch owns approval and cancellation; the tool forwards cancellation to its child process and awaits settlement. `Foreground::render` projects settled output to model text.
