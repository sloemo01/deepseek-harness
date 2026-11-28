# Windows process primitives

English | [中文](README.zh.md)

The command-line encoder is portable. On Windows, supply an absolute executable and working directory and the complete child environment. The pipe launcher starts the child suspended and adds it to a kill-on-close Job Object before resuming it. Only the three child pipe handles may be inherited. The caller owns I/O draining and can observe the direct exit separately from the job's active-process count.

This unit launches under the current token; it does not implement restricted-token or private control-descriptor inheritance.
