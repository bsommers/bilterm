# Future enhancements

Ideas that are not scheduled for a release yet. Add new items at the top; move an item into a milestone plan when it is picked up.

## Optimize redraw, especially with large scrollback buffers

**Status:** observed by the owner, not yet profiled or diagnosed.

**Observation.** Switching layouts (for example tabbed to tiled to stacked) causes a lot of redraw and scrolling of the full session history. The cost seems to grow with the size of the scrollback buffer.

**Goal.** A layout switch, a pane resize and a focus change should cost roughly the same however much scrollback the panes hold. Only the visible rows should be recomputed or repainted.

**Leads to check (unverified).**
- `VtParser::resize` in `src/vt/mod.rs` rebuilds the parser and replays the stored stream when the column count changes (reflow). With a large scrollback that replay is proportional to history size, and a layout switch changes pane widths. Check whether a width change always replays everything, and whether the replay can be limited to the visible region, deferred, or done off the UI thread.
- The per-pane canvas cache (`src/ui/canvas_cache.rs`) is keyed on the canvas rect and grid size, so any layout change invalidates it. Measure how much of the cost is a cache miss versus a reflow.
- Scrollback is read through `set_scrollback` probes (`scrollback_used_rows`); check whether anything calls it per frame or per pane on a layout change.
- The host-terminal diff: a layout switch changes most cells, so the whole screen is rewritten. Check how much of the visible stall is output volume and how much is computation.

**First step.** Add a measurement before changing anything: a headless benchmark that fills a pane with, say, 100k scrollback rows, switches layouts, and records time per stage (reflow, paint, diff, write). `tests/perf_render_frame.rs` is the existing measurement harness to extend.

**Done when.** The benchmark shows layout-switch time roughly flat as scrollback grows, and the reflow cost is bounded.
