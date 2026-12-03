# Lineage from the AI OS plan

Part of the [PR3 documentation](README.md).

The original plan put identity, memory and action policy in a secure operating system. PR3 moved those responsibilities into an embeddable runtime so the same design could be tested on existing phones and computers. It kept the rule that a model may propose an action and the user’s device decides whether to authorize it. [ADR-002](adr/002-trust-architecture.md) records the conditions for revisiting a verified microkernel.
