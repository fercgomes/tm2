# tm2

Read `docs/design.md` before changing anything. It holds the decisions, the primitives and the build phases.

Speed is the first principle. Follow the "Performance rules" in the design document in every change: the UI thread never does network, disk or process calls; every action shows on screen in the same frame; nothing repaints while idle; memory holds only what is on screen and every cache has a limit. Measure against the budgets there before calling work done.

No em-dashes in any text, code comment or copy.

Full auditability: anything an agent decides and anything tm2 does on its own or on request goes through `tm2_core::audit`. A feature that acts without logging is unfinished.

Everything configurable: behavior a person might want different (which agent, how often, whether to act on its own, whether to notify, limits) is a setting with a sensible default, never a constant only the code can change. Every setting is edited in the Settings window (`crates/ui/src/settings.rs`); never tell the user to edit a file. The files under `~/.config/tm2` are only where the values are kept.
