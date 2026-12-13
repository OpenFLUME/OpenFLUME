# OpenFLUME browser UI: feature inventory

Specification input for the egui rewrite. It describes the behaviour of the
current TypeScript/React UI (`src/ui/**`, `src/App.tsx`), as covered by the
Playwright specs and the user manual, and notes which parts are portable logic.

**Tags**

- `[L]` pure logic. No React, DOM or store. Portable as-is and unit-testable.
- `[S]` store/session semantics. Pure state transitions over the model. Port to a
  UI-agnostic Rust state module (`src/ui/store.ts` is the reference).
- `[P]` presentation. Widget, layout or pointer work. Re-implement in egui.
- `[I]` platform I/O. localStorage, file download/upload, `fetch`, Web Worker,
  clipboard. Needs a native replacement (filesystem, dialogs, HTTP, threads).

**Test references**

- `e2e/<name>#N` is the Playwright spec `e2e/<name>.spec.ts`, test number N (or
  the title prefix). Short names: `net` = network, `ana` = analysis-redesign,
  `cor` = connection-orientation, `dia` = diary, `exl` = example-link,
  `fc` = fluid-catalogue, `fch` = formula-chips, `fco` = formula-correlation,
  `pid` = pid-canvas, `rh` = release-hardening, `rep` = repeat,
  `set` = settings-tabs, `stu` = studio-shell, `swp` = sweep,
  `wsb` = workspace-sidebars.
- `ui:<name>` is `src/ui/tests/<name>.test.ts(x)`. Most logic modules have a
  matching test of the same name.

**Source paths** are relative to `src/ui/` unless they start with `src/`.

---

## 0. Architecture facts that shape the port

- Single zustand store (`ui/store.ts`, ~2300 lines) holds the model
  (`baseConfig` = file body, `config` = resolved active variant), selection,
  results, run history, undo/redo, unit prefs, view state. It is the only model
  source. `config` is always derived from `baseConfig` + `activeVariantId`.
- Every config mutation goes through `commitConfig` (store.ts). It: writes the
  edit back to the base or to the active variant patch (`diffVariant`), marks
  dirty, marks results stale (unless `stale:false`), re-serialises the canonical
  `.fn` text, and autosaves to localStorage synchronously.
- Undo/redo: snapshot of the FILE (`baseConfig` + `activeVariantId`). Cap 100.
  In memory only. Cleared on New, Load and Example (`clearedSession`).
- `App.tsx` mounts `StudioShell` only. Global hooks: shortcuts and live
  validation (`shell/appBehavior.ts`). Only `StudioShell` is mounted by `App.tsx`; `shell/common.tsx` is the shared chrome it composes.
- Solver runs in a Web Worker (`solverWorker.ts`, `workerClient.ts`,
  `workerProtocol.ts`). Cancel terminates and respawns the worker (solve loops
  are synchronous and cannot receive messages).
- Companion server `scripts/serve.ts` (Node, localhost): static `dist/` plus a
  component-library API (section 12). Optional. The app degrades without it.
- Session-only (not persisted): sweeps, plots, colour-by, colour-domain
  overrides, 3D camera, time index, undo stack, command palette, settings tab,
  open group tabs, pending tools.

---

## 1. App shell and layout

### 1.1 Overall frame
- Layout: Toolbar (top), then a body row: project outline (left) | main (tab strip
  + centre view) | properties inspector (right, contextual). No bottom drawer;
  run outcome lives in the toolbar pill and per-element status in the outline.
  `shell/studio/StudioShell.tsx` [P]
- Outline open by default. Toggle with Ctrl/Cmd+`\`. Hide button `◂`
  (`studio-outline-hide`), show button `▸` (`studio-outline-show`). `stu#2`
  [P, S-state `outlineOpen` is local React state, not in store]
- Inspector mounts only when `showCanvasSidebars(activeTab)` (activeTab ==
  `editor`, which includes group tabs) AND `selection.kind !== "none"`. Width
  default 300 px, clamped 240–560 px, resized by dragging its left edge
  (`role=separator`, "Resize properties panel"). `StudioShell.tsx`,
  `workspaceLayout.ts` [L for the predicate], `stu#3`, `wsb#1-2` [P]
- Each centre view is wrapped in `ViewErrorBoundary` (names: "Canvas view",
  "Setup view", "Results view", "Sweep view", "Property panel"). A crash in one
  view does not take the shell down. `ViewErrorBoundary.tsx`, `ui:errorBoundary`
  [P]

### 1.2 Workspace tabs (`shell/common.tsx` `WorkspaceTabs`)
- Strip order: **Model** (`editor-tab`), then one closable tab per open subnetwork
  (`group-tab-<id>`, label = group label, `×` closes), **Setup** (`config-tab`),
  **Sweep** (`sweep-tab`), **Results** (`results-tab`). `role=tablist`, tabs are
  `role=tab` with `aria-selected`; Enter/Space activates. `wsb#1,2` [P]
- `setActiveTab` for a non-canvas view clears `activeGroupTab`. Selecting Model
  clears it too. `store.ts` setActiveTab, `workspaceLayout.ts` [S]
- Tab state survives switching: plots, selection and results live in the store,
  not in the views. `ana#6` [S]
- Keyboard traversal is trapped inside the Text modal while it is open. `wsb#3` [P]

### 1.3 Project outline (`shell/studio/ModelOutline.tsx`)
- Searchable tree over the whole project. Filter box `outline-filter`
  ("Filter the project outline"); the filter narrows every section at once.
  Reordering is disabled while the filter is active. `stu#2` [P + L for `rowMatches`]
- Sections (`outline-section-<id>`, each titled with count):
  - **Setup**: rows Solver (annotation `steady · tol …` or `transient → … s`),
    Physics (momentum flux / kinetic energy flags), Fluids (+ one child row per
    named fluid, `fluid-<name>`), Species (counts), Units (active preset),
    Extensibility. Row click opens Setup on that section (`openConfig`). `stu#1` [P]
  - **Fluid nodes**: `outline-item-<id>`, glyph matches canvas (circle internal,
    rounded square boundary). Empty hint "Place nodes from the canvas rail."
  - **Branches**: hint "Connect two nodes to create a branch."
  - **Solid nodes** (diamond; dashed when ambient), **Conductors**,
    **Subnetworks** (label), **Notes**.
  - **Results**: every recorded run, newest first, with label
    `<name> · <variant name>`. Row status: converged (ok) or not (error).
    Star toggles baseline pin (`★`/`☆`, "Pin as comparison baseline"). `×` discards.
    Header actions `outline-save-runs` ("Write <name>.runs.json") and
    `outline-discard-runs` (confirm; disabled while running).
- Row click: `jumpTo` sets selection, switches to Model tab, clears group tab,
  requests a canvas focus (pan/zoom to element). `stu#1` [S]
- Element status icon (right edge): amber triangle "Needs attention" when a
  readiness check flags the element (`core/modelAdvisor.ts`
  `assessModelReadiness`: checks `boundaries`, `connectivity`, `fluid`,
  `solve-settings`, `topology`); red circle "Error" when a validation error
  names the element. Healthy rows show nothing. A collapsed section shows the
  worst icon among its rows. `ModelOutline.tsx` `entityStatus` [L for the rule, P for icons]
- Drag-reorder within a section (presentation-only; undoable; does NOT mark
  results stale). `reorderEntity` in store [S]. Manual §6.11.
- `M` marker on rows overridden by the active variant ("Overridden by the active
  variant"). `ModelOutline.tsx` [P]
- Hover card on any element row: identity, endpoints, 2–3 defining parameters,
  solved values if a run is displayed. `entitySummary.ts` `summarizeEntity` [L],
  `components/HoverCard.tsx` (width 260, gap 8) and `useHoverAnchor.ts` [P]
- Footer hint: "Press Ctrl+\ to hide the panel".
- Variant picker sits at the top of the outline (see section 9).

### 1.4 Toolbar (`components/Toolbar.tsx`), left to right
- Logo (`logo.svg`, collapsed to `favicon.svg` when narrow) `[P]`
- **Network name** input (`network-name`, "Network name (used as the save-file
  name)"). Commit on blur or Enter, revert on Escape, empty becomes
  "Untitled network". Dirty dot `network-name-dirty-dot` ("Unsaved changes",
  `role=status`). `NetworkNameInput` [S for commit rule, P for widget]
- Variant pill `toolbar-variant` (only when a non-Base variant is active; click
  opens palette). See 9.
- **New** (`toolbar-new`) opens the New-model dialog (section 11.2).
- **Save** (`toolbar-save`). Title: "Save model (.fn) and results (.runs.json)"
  when runs exist, else "Save model (.fn)". Disabled while an operation is
  preparing or running. `[I]`, see 10.
- **Load** (`toolbar-load-trigger` → hidden `toolbar-load-input`, accepts
  `.fn,.json`). Title "Load model (.fn) or results (.runs.json)". `[I]`, see 10.
- **Undo** (`toolbar-undo`, "Undo (Ctrl/Cmd+Z)") and **Redo** (`toolbar-redo`,
  "Redo (Ctrl/Cmd+Shift+Z)"). Disabled when the stack is empty. `[S]`
- **Examples ▾** (`toolbar-examples`, `aria-label` "Load an example model"):
  grouped `<select>` of 14 examples (section 11.1). `[P]`
- **Unit preset** (`toolbar-unit-preset`): SI, Metric engineering, US customary.
  Shows a disabled "Custom" entry when preferences match no preset. `[S]`
  (`units.ts` `activeUnitPreset`, `setUnitPreset`)
- **Commands** (`toolbar-commands`, "Command palette (Cmd/Ctrl+K)"). Section 1.5.
- **Docs** (`toolbar-docs`): external link to `https://openflume.github.io/`,
  new tab. `exl#5` (test "the toolbar links to the documentation site")
- **Run** group (its own group, so it is last to be clipped):
  - **Run** (`toolbar-run`). Primary button. Label `Run` / `Running…` /
    `Preparing…`. Disabled when `operationBusy` or a sweep is running (title:
    "A parameter sweep is running — manual Run is paused (see the Sweep tab)").
  - **Cancel** (`toolbar-cancel`, danger), shown only while running.
- **Status group**:
  - "Fluid init failed" pill (`toolbar-fluid-error`, `role=alert`). Shown when a
    CoolProp init failure is recorded. Cleared when the model stops using real
    fluids. `[S]`
  - Transient progress bar (`toolbar-progress-bar`): fill = t/endTime, text
    `t = X s / Y s · dt = Z s`.
  - Steady progress (`toolbar-progress-steady`): `Iter n · residual r`.
  - **Health pill** (section 1.6).
- Toolbar never overlaps and Run stays usable at 760–1440 px. `rh#R2` [P]

### 1.5 Command palette (`shell/CommandPalette.tsx`)
- Overlay (`command-palette`, dialog "Command palette"), input
  `command-palette-input` ("Type a command or an element id…"), search aria
  "Search commands", list items `command-<id>` with a hint tag, "No matching
  commands." empty state. Ctrl/Cmd+K toggles. Keys: ArrowUp/ArrowDown move,
  Enter runs, Escape closes. `stu#4` [P]; the filter/keyword match is [L].
- Commands (built on open):
  - Solver: **Run simulation** (`run`), or **Cancel run** (`cancel-run`) while
    running.
  - Model: place **Place internal node**, **Place boundary node**,
    **Place solid node**, **Place ambient node**. Each adds the node at the
    viewport drop position with defaults: fluid nodes P=101325 Pa, T=293 K
    (internal also volume 0.1 m³); boundary P/T only; id from `N…`/`B…` (unique).
    `canvasPalette`/`dropPosition` [L for defaults].
  - View: **Go to Setup** (`open-settings`), **Go to Model canvas** (`tab-model`),
    **Go to Results** (`tab-results`), **Go to Sweep** (`tab-sweep`).
  - Jump: **Go to node <id> (<label>)**, **Go to branch <id> (from → to)**,
    **Go to solid node <id>**, **Go to conductor <id> (from ↔ to)**. Jump selects,
    switches to Model, and requests canvas focus.
- Palette open/close state is in the store (`showCommandPalette`), so any surface
  can open it.

### 1.6 Health pill (`Toolbar.tsx` `HealthPill`)
Priority order, first match wins:
1. **N issue(s) to fix** (`toolbar-health`, pill danger). Clickable. Opens the
   issues popover (`issues-panel`, portaled to body, z-index 100, above the
   canvas, `role=dialog` "Validation issues (N)"). Each item (`issue-item`,
   `role=alert` list) selects the element named in its message
   (`matchSelectionFromError`, [L]) and switches to Model. Closes on outside
   click or Escape. `net#34` (occlusion probe), `selectionFromError.ts` [L]
2. **Loading fluid properties…** (`runStatus === loadingFluids`, info).
3. **Solving…** (`running`, info).
4. **Cancelled** (`toolbar-status`, warn). Title: "partial results retained".
5. **Converged / Not converged · N iter · residual r** (steady), or
   **· N steps** (transient). Pill ok or danger. Suffix `· stale` (warn) when
   `resultStale`.
6. **Ready to solve** (muted) when no issues and no run.
- `role=status`, `aria-live=polite`.
- Validation is live: `useLiveValidation` re-validates 300 ms after each config
  change (debounced). A fresh untitled model with no nodes, solid nodes, branches
  or conductors is NOT validated (no "No branches defined" noise). `shell/appBehavior.ts` [L + S]. `rh#R4`

---

## 2. Canvas editing (Model tab and subnetwork tabs)

Canvas = React Flow (`components/FlowCanvas.tsx`, ~3500 lines). Keep the
behaviour; the geometry rules are in `canvasGeometry.ts` [L].

### 2.1 Rail (`components/CanvasRail.tsx`, left, presentation only)
- Group **Canvas tools**:
  - **Select** (marquee multi-select; `setMultiSelectActive(true)`). Hint "Drag a
    marquee to multi-select".
  - **Pan** (default; drag to move the canvas).
  - **Inspect properties** (`toggleInspectMode`). Enabled only with a converged
    run ("Needs a converged run"). Shows the selection-inspect plot (section 7.6).
  - **3D view** / **Schematic view** (`canvas-3d-toggle`), see 2.8.
  - **Show labels** / **Hide labels** (`canvas-labels-toggle`), see 2.6.
  - **View options** menu (`canvas-view-options-toggle`, `canvas-view-options-menu`).
    Checkboxes: Elements (Fluid nodes, Thermal nodes); Connections (Fluid
    branches, Conduction ties, Convection ties, Radiation ties). Outside click
    and Escape close it. `Reset` (`canvas-view-options-reset`) when any hidden.
    Pure viewing filter; persisted; does not touch the model. `[S]` (persisted, see 10)
- Group **Fluid nodes**: **Internal node** (`add-internal-node`), **Boundary node**
  (`add-boundary-node`). Click places at viewport centre, snapped to grid. Drag
  places at pointer (`canvasDnd.ts`, MIME `application/x-fluids-network-element`).
- Group **Thermal nodes**: **Solid node** (`add-solid-node`), **Ambient node**
  (`add-ambient-node`). Same placement.
- Group **Annotations**: **Text note** (`add-note`).
- Group **Model views**: **Text view** (`canvas-text-view`), **Table view**
  (`canvas-table-view`). Open the Model Text / Model Table dialogs (section 4).
- Each button has an icon-only face with a hover/focus tooltip that unfurls the
  label, domain tag and hint. Button `aria-label` carries the same text.
- Rail is "Model builder tools" (`aria-label`). Rail presentation is separate
  from the canvas so it can be placed independently.

### 2.2 Node creation
- Fluid node: `addNode` [S]. `id` from `createId`. Boundary and internal defaults as
  above. `ui:canvasPalette`, `ui:canvasDnd`.
- Thermal node: `addSolidNode`. Solid vs ambient node types.
- Drop position: `canvasDropPosition()` converts the viewport centre (click) or
  pointer (drag) to flow coordinates, then grid snaps. `dropPosition.ts` [L]
- Freshly placed nodes are not validated until the model is authored (section 1.6).

### 2.3 Branch (fluid) and conductor (thermal) creation: two gestures
The chooser decides the component type. Both gestures are in the manual §6.4.

**Gesture A: drag from a handle to a handle (no tool armed).**
- `onConnect` (FlowCanvas.tsx) computes what may connect. Fluid branch: all
  branch component types if the endpoints are legal. Conductors: each kind whose
  endpoint rule passes. Opens **Connect with** chooser (`Choose connection type`,
  "Move connection menu"):
  - Flow sections by category: **common flow**, **advanced flow**, **custom flow**
    (from `BRANCH_COMPONENTS`, categories `common`/`advanced`/`custom`).
  - **Thermal ties** (`CONDUCTORS`: Conduction, Convection, Radiation).
  - **+ Create custom component** (opens ComponentEditorDialog, section 3.10).
  - Refresh local components (`↻`, "Refresh local components").
  - Cancel. Escape also closes.
- Choosing an entry creates the element with that component's defaults and selects it.
- Illegal endpoints: a red banner (`canvas-connect-error`) explains the rejection.
  It does not auto-dismiss; the next interaction clears it. `net#9`, `cor#*`, `pid`.
- Dropping or clicking onto a **group container** with more than one qualifying
  member opens **Select member node** (`memberPicker`). Exactly one connects straight through.

**Gesture B: click-click with a component armed.**
- Arm a component in the rail or palette (`branchTool` = component type,
  `conductorTool` = conductor kind; store `setBranchTool`, `setConductorTool`).
- Click source node, then target node. Connection is created immediately with the
  armed defaults. The tool stays armed.
- Hint banner `canvas-connect-hint`: "click a source node, then click a target
  node to connect" → "now click the target node". Clicking the armed source a
  second time releases it.
- Eligible handles grow 5 → 7 px with a gold outline (`--select`). Before a source
  is picked, eligible means "can start this connection"; after, "legal partner".
  Ineligible handles are left alone.
- `pendingSourceNodeId` / `pendingConductorSourceId`: store [S].
- Stale armed tool (a removed local component) is reset to null by a library
  subscription. `componentLibrary.ts` `resolveBranchTool` [L], `store.ts` tail [S].

**Escape unwinds one level per press:** chooser → member picker → pending source →
armed tool. Clicking empty canvas drops the pending source and clears selection
but keeps the tool armed. `FlowCanvas.tsx` onKey.

**Connection rules** (`connectionRules.ts` → `core/topology.ts`, the single source of truth) [L]:
- Fluid branch joins fluid nodes only, no self-link.
- Conduction and radiation join thermal (solid/ambient) nodes only.
- Convection requires exactly one fluid and one thermal endpoint.
- Helpers: `fluidBranchEndpointError`, `conductorEndpointError`,
  `compatibleConductorNodeIds`, `compatibleConductorKinds`, `canStartFluidBranch`,
  `canStartConductor`. `ui:connectionRules`, `ui:connectionGeometry` (P&ID
  orientation: horizontal left→right, vertical thermal bottom↔top, recomputed on
  drag, group edges use container geometry).

### 2.4 Selection
- Single selection kinds (`Selection`): node, branch, group, solidNode, conductor,
  note, multi, none. `types.ts` [S]. `setSelection` [S].
- Click selects. Shift-click adds (React Flow `multiSelectionKeyCode="Shift"`).
  Marquee with the Select tool (`selectionOnDrag`). `canvasSelection` holds
  node ids of the React Flow multi-selection [S].
- Multi-selection of mixed kinds becomes `selection.kind="multi"` → MultiPropertyPanel.
- **Selection-actions menu** (`selection-menu`, role toolbar "Selection actions"),
  floating at the selection:
  - **Duplicate** (if allowed).
  - **Repeat…** (not in subnetwork tabs). Disabled with a reason when the seam is
    ambiguous or the selection is a boundary node. `rep#3,8`
  - **Split…** (only for a single pipe or heatedPipe branch). `rep#7`
  - **Create subnetwork** (needs ≥2 ungrouped members; else disabled with
    "Select at least two ungrouped nodes"). Also Ctrl/Cmd+G.
  - **Delete**.
- Deleting: Delete/Backspace on canvas removes the selection (`deleteSelected`).
  Removing a node or branch cascades to dependent entities as the store defines
  (`removeNode`, `removeBranch` [S]).
- Selection survives view switches (store state). `wsb#1`.
- `selectionExistsIn` [S]: selection is dropped when its entity vanishes, except
  multi (kept while any member survives).

### 2.5 Duplicate, repeat, split (structural copies)
- **Duplicate** (Ctrl/Cmd+D, menu, global shortcut when not typing). `duplicateSelection`:
  - Nodes and internal edges are cloned via core `repeatUnit` Duplicate mode:
    crossing conductors dropped, literal copies (not linked), canvas offset
    +30/+30, id naming first-free (`j → j1`), labels `<label> copy`,
    expression references remapped to the copies.
  - A single branch is cloned as `<label> copy` with a new id.
  - Announces "Duplicated N nodes, M branches, K conductors" via `duplicateNotice`
    (`canvas-announce`, `aria-live`), and selects the new ids. `net#33`. `[S]`
- **Repeat** (`RepeatDialog.tsx`, `repeat-dialog`). Chains the selected unit into
  N total instances. The seam branch is derived, or disambiguated by a `multi`
  selection. Fields: **count** (`repeat-count`, integer 2–200, total including the
  original), **Link parameters** (`repeat-link-params`), **canvas offset X/Y**
  (`repeat-canvas-x/y`), **physical offset X/Y/Z** (`repeat-physical-x/y/z`, 3D
  spacing), summary (`repeat-summary`), spacing error (`repeat-spacing-error`),
  reason when disabled (`repeat-reason`), warning when a controller references
  the unit (`repeat-uncloned-warning`). Accept `repeat-dialog-accept`, cancel
  `repeat-dialog-cancel`. Submit error `repeat-submit-error`. Escape cancels,
  Enter submits, Tab trapped. Success is exactly one undo step and selects the
  created nodes. `rep#1,2,6,8`, `ui:repeatDialog`, `ui:repeat`, `ui:repeatStore`,
  `ui:repeatGuardParity`. Logic: `repeatSelection.ts` (`analyzeRepeatSelection`,
  `buildRepeatArgs`, `parseRepeatCount`, `deriveRepeatDefaults`,
  `unclonedUnitReferences`) [L], `store.repeatSelection` [S].
- **Split** (`SplitPipeDialog.tsx`, `split-dialog`). Divides one pipe or heatedPipe
  branch into N equal series segments (count total, 2–200). Length, elevation
  change and UA are divided, not duplicated (copy changes with the link checkbox,
  `split-link-params`). Fields: `split-segments`, summary `split-summary`, errors
  `split-submit-error`, `split-uncloned-warning`, buttons `split-dialog-accept`
  and `split-dialog-cancel`. `rep#4,7`, `ui:splitPipeDialog`. Logic:
  `analyzeSplitSelection`, `parseSplitCount`, `buildSplitArgs`, `resolvedBranchLength`
  [L]; `store.splitBranch` [S].
- Both are one undo step, select the created ids, and announce via `duplicateNotice`.
  A failed no-op creates no undo entry.
- Non-pipe branches and node selections do not offer Split. `rep#7`

### 2.6 Labels and zoom tiers
- **Labels toggle** (`showLabels`, persisted, default on). Off draws a pure P&ID of
  glyphs and runs. Values stay readable in the property panel and results. `[S]` `labelLayout.ts` [L]
- **Zoom tiers** (`zoomTiers.ts`) [L]. Full ≥0.6 (dense 0.75): names, live result
  chips, secondary metrics. Names ≥0.45 (dense 0.6): names and compact chips, no
  readouts. Sparse ≥0.3: selected or hovered names, boundary and subnetwork labels.
  Hidden below 0.3. "Dense" means ≥50 elements (`DENSE_ELEMENT_COUNT`).
- Labels counter-scale by 1/zoom so text keeps a constant screen size
  (`counterScale`, `ZoomStableLabel.tsx`). `ui:zoomTiers`.
- `labelLayout.ts` `layoutLabels` [L]: one deterministic declutter pass per frame.
  Identical adjacent labels collapse to `Name ×N`. Overlapping labels are culled by
  tier and selection.
- Boundary nodes keep their name one tier longer than other nodes. Full detail
  never culls.

### 2.7 Notes (`CanvasNote.tsx`)
- Placed via the Text note tool (or drag). Text card, grows with its text.
  Placeholder "Write a note…", textarea aria "Note text".
- Edit in place by double-click. Escape discards. Ctrl/Cmd+Enter commits.
- Corner resize handle pins an explicit box (the text scrolls inside). Clearing
  Width or Height in the panel returns to fit-to-text.
- Note dimensions: default width 180; min 90 × 60. Notes inside a subnetwork tab stay pinned there.
- Edits and moves do NOT mark results stale (`stale:false`, excluded from the
  provenance hash). Drag snaps to the corner grid. `ui:canvasGeometry`, `ui:groups` [S]

### 2.8 3D / physical layout (`physicalLayout.ts`, `projection3d.ts`, `Canvas3DControls.tsx`)
- Toggle **3D view** / **Schematic view**. The 3D view is a projection of the SAME
  model onto physical `position` (metres), not a second model. Session-only
  (`canvasView`, `camera3d`), so toggling never dirties the model. `[S]`
- Placement: physical positions (metres) projected to screen via
  `physicalLayout` (`DEFAULT_METRES_PER_PIXEL = 0.05`, `deriveMetresPerPixel`).
  Elements without a position fall back to a laid-out position. `[L]`
- Camera (`projection3d.ts`) [L]: presets **Iso** (default, tilted schematic),
  **Front**, **Top**, **Side** (`VIEW_PRESETS`). Pitch clamped; yaw normalised.
  Depth fades: near opacity 1, far 0.55.
- Controls: axis triad (`canvas-3d-triad`, 62 px, X red, Y green, Z cyan, yaw and
  pitch in its aria label); camera presets group ("Camera presets"); readout
  `canvas-3d-readout`. Drag orbits (≈0.4°/px). Middle/right drag pans
  (`panOnDrag [1,2]`). Selection drag disabled in 3D. `FlowCanvas.tsx` [P/S]
- Physical position edits: **Position (m)** X/Y/Z fields (`PhysicalPositionFields`).
  `physicalLayout.projectLayout` [L].
- `ui:projection3d`, `ui:physicalLayout`.

### 2.9 Grid and snapping
- Grid `CANVAS_GRID_SIZE = 15` px. Element positions snap on drag stop. Fluid nodes
  snap their origin by size (boundary 26, internal 22); solid nodes 26; groups
  140 × 80 (`snapOriginToGrid` with the group size). `FlowCanvas.tsx` `onNodeDragStop`, `ui:canvasGeometry` [L]
- Canvas viewport: `minZoom 0.2`, `fitView` padding 0.15 with `maxZoom 1.25`.
  `FitOnLoad` fits once per `configEpoch` (a wholesale replacement such as New,
  Load or Example, or a variant switch) and per group tab, never on incremental
  edits. `rh#R3`, `net#35` (complex example fits inside the canvas). `[S]` for epoch, `[P]` for fit

### 2.10 Groups and subnetworks
- **Create subnetwork**: from ≥2 ungrouped members (menu or Ctrl/Cmd+G). `addGroup`
  with the node ids; the group container appears. `net#12,29`. `[S]`
- **Group container** (`GroupContainer.tsx`, `group-container`): coloured slab with
  label, member count. Double-click opens its tab. The button "Open subnetwork
  <label>" (`title` "Open subnetwork tab (or double-click)") does the same.
  `openGroupTab` [S], `ui:groups` [S].
- **Subnetwork tab**: a `FlowCanvas` with `groupId` showing only members plus
  **ghost ports** for cross-boundary connections (drawn dashed on the main canvas;
  ghost colour `#7a7a7a`). Canvas tools stay available. `wsb#2`. `ui:groups`
- Retargeting an endpoint across a group boundary is done in the property panel
  (section 3.3). `net#13`
- **Ungroup**: members return to the main canvas with positions preserved.
  `removeGroup` [S]. Groups never affect results (`net#14`).
- Close group tab: `closeGroupTab`. Removing a group closes its tab. `[S]`

### 2.11 Colour by result (`colorData.ts`, `components/FlowCanvas.tsx` legend)
- **Color by** select (`color-by-select`, aria "Color by"), top-right panel. Options:
  `None` plus every channel field from the channel registry, grouped by element
  kind (Fluid nodes, Branches, Solid nodes, Conductors). Same registry feeds plots
  and tables. `colorByGroups` [L]. `ui:colorData`, `ui:channels`.
- Fields (Node): Pressure, Temperature, Density, Enthalpy, Internal energy, Entropy,
  Specific heat, Viscosity, Thermal conductivity, Speed of sound, Gas volume,
  Quality, Front fraction, Wetted (0/1). Branch: Mass flow, Pressure drop,
  Velocity, Volumetric flow, Mass flux, Dynamic pressure, Reynolds, Mach,
  Liquid fill (fluid-front). Conductor: Heat rate, Heat flux, Heat transfer
  coeff, Wetted fraction.
- Ramps (`colorData.ts`) [L]: unsigned 5-stop cyan → pale → orange → red; signed
  quantities (mass flow, heat rate) use a diverging cyan–white–orange ramp anchored
  at 0. Elements lacking the quantity are muted.
- Source of colour by state: before a run or when stale, initial and boundary
  conditions; after a steady run, the converged field; after a transient run, the
  time scrubber's index.
- **Legend** (`canvas-legend`): quantity, unit, and domain gradient
  (`canvas-legend-gradient`). Range sliders (`canvas-legend-slider-min/max`,
  aria "Scale minimum" / "Scale maximum") that set the pinned domain. Keyboard
  arrows nudge 2% of the span. Reset to automatic range (`canvas-legend-reset`).
  Pinned domains are session-only (`colorDomainOverrides` keyed by ColorBy). `[S]`
- Legend note `canvas-legend-initial-note` when showing pre-run initial values.
- `net#22,24`, `fco`, `pid#3`.

### 2.12 Time scrubber (transient results)
- Panel `time-scrubber-panel` (keyboard focusable). Play/Pause (`time-scrubber-play`,
  aria Play/Pause), step back/forward (`time-scrubber-back/forward`,
  "Step back"/"Step forward"), slider `time-scrubber` (aria "Time index").
  ArrowLeft/Right step by one sample. `setTimeIndex` [S].
- Scrubbing updates node labels and colours. `net#23`.

### 2.13 Inspect mode and selection inspect plot
- Inspect mode (rail toggle, needs a converged run). Clicking reads every
  available result property for the selection. Shows `selection-inspect-panel`
  ("Selected properties", closable via `Close selected properties plot`), with
  one row per channel (`channelsForSelection`, `selectionInspect.ts` [L]).
  `hasInspectableResult` [L]. `pid#3`

### 2.14 Hints, announcements, empty state
- `canvas-empty-hint`: "Get started" overlay when there are no nodes. Text: start
  with a boundary and an internal node from the model rail, then connect.
- `canvas-announce` and `subnetwork-announce` are `aria-live` regions.
- Canvas legend and global map are overlay panels (`Panel`, React Flow).
- **Global map** (`global-map-panel`, bottom-right): minimap card, collapsible
  (`global-map-toggle`, "Collapse global map" / "Expand global map"). Expanded by
  default. Preference persisted (`fluids-network-global-map-v1`, `"0"` = collapsed).
  `net#27`, `utils.ts` [I]

### 2.15 P&ID glyphs (`PidSymbol.tsx`, `EntityGlyph.tsx`) [P]
- Branch glyphs by component type: pipe (plain run), valve (centred bow-tie),
  check valve, relief valve, dynamic check valve, pump, flow source (directional),
  orifice, cavitating venturi, resistance, bend, area change, regulator,
  heated pipe, pressure-drop table, custom resistance, rectangular channel,
  capillary channel, local component (user). Conductor glyphs: conduction,
  convection, radiation.
- Runs are straight, with no arrowheads. Reversed solved flow: dashed run and a
  flipped directional symbol (`edgeSymbolRotation`, `isDirectionalSymbol`).
- Result chips: signed mass flow, no duplicate icon, offset off the run. `pid#1-3`, `cor#6-7`.
- Fluid node glyph: internal circle (`#2f91c6`), boundary rounded square
  (`#2fa396`). Solid node: diamond (`#cd8570`), ambient dashed darker (`#a16353`).
  Palette rule: amber (`--select` `#c99a43`) belongs to selection only. `canvasPalette.ts` [P]
- Element readouts (chips): pressure, temperature, mass flow, heat rate, etc.,
  when the zoom tier and labels allow (section 2.6).

### 2.16 View options summary
- Visibility toggles (section 2.1) affect what is drawn, not what exists.
  `canvasVisibility` persisted (`fluids-network-canvas-visibility-v1`). `ui:canvasVisibility`.

---

## 3. Property editing

### 3.1 Panel shell (`components/PropertyPanel.tsx`, ~3200 lines)
- Mounted in the inspector. Empty state: "Select a node, branch, or group to edit
  properties." Heading by selection: Node, Solid Node, Branch, Conductor,
  Subnetwork, Note, "N selected" (multi).
- Results block at the bottom of an element panel (`property-panel-results`):
  solved values for the selection, tagged stale (`property-panel-results-stale`)
  when the model changed since the run. `SelectionResults`, `selectionInspect.ts` [L].
- `ViewErrorBoundary` ("Property panel") wraps it. `[P]`
- Field widgets: `TextInput`, `MultilineInput`, `NumberField`, `UnitInput`,
  `FormulaUnitInput`, `FieldSelect`, `NodeDropdown`, `AllNodeDropdown`. Enter
  commits; Escape reverts (number and unit inputs). `[P]`

### 3.2 Multi-selection (`MultiPropertyPanel.tsx`, `multi` selection)
- Groups the selection by kind. Bulk-edits shared numeric fields; differing
  values show **Mixed**. Commits through `updateEntities` as ONE undo step. Updates
  whose id no longer exists are skipped; if none apply, no undo step is burned.
- Excluded from bulk edit: labels, endpoints, schedules, gas cushions, property
  specs, convection models, physical positions. `ui:multiPropertyPanel` [S]

### 3.3 Per-entity fields

**Fluid node** (`node` selection). Panel sections:
- Identity: **Label**, **Type** (Internal / Boundary), **Subnetwork** (None or
  group), **Fluid** (only when named fluids exist; `Default` or named).
- **Position (m)** X / Y / Z (physical; separate from diagram X/Y).
- Conditions: **Pressure**, **Temperature**, **Volume** (internal only),
  **Heat Input**. Boundary nodes add **Pressure Schedule** and **Temperature Schedule**
  (section 3.6).
- **Trapped gas cushion** (internal nodes): **Initial Gas Volume** and **Polytropic
  Index (1.0–1.4)**. (PropertyPanel.tsx)
- Real fluid only: **State variable** = Temperature | Vapour quality. The two are
  mutually exclusive; choosing one clears the other's field. Quality not offered
  for analytic fluids.
- **Cryogenic front inlet** (boundary nodes, [0,1]) shown only when some convection
  conductor opts into cryogenic front transport.
- **Composition** group (when species are declared): one mass fraction per species,
  running sum (`mass-fraction-sum`), **Normalize to 1** (`mass-fraction-normalize`).
  Partial entry allowed; the sum must reach 1 to solve. `MassFractionsField`. `ui:speciesEditor`.
- **Reacting junction (combustor)** toggle (`node-junction-toggle`): CEA propellant
  pair, efficiency, named ideal-gas product fluid, oxidizer/fuel role per inbound
  branch. Junction results section (`junction-results`, `junction-results-clamped`).
  `JunctionSection`, `ui:junctionUi`, `ui:reactingJunction`.
- Wetness field for two-phase nodes (`NodeWetnessField`).
- Solved values and staleness (section 3.1).

**Solid node** (`solidNode`): **Label**, **Type** (Solid / Ambient), **Subnetwork**,
**Position (m)**, **Temperature** (`SolidPropertyField`, five modes, section 3.5),
**Mass** and **cp** (solid only), **Heat Input**. Ambient nodes add
**Temperature Schedule**.

**Branch** (`branch` selection):
- **Label**. **From** and **To** are dropdowns (not text): selecting a different
  node retargets that endpoint in place, keeping id, label and parameters. The
  list is grouped by subnetwork so an endpoint can move across a group boundary
  (into, out of, or between groups). `net#13`, `ui:groups`. `[S]` (`updateBranch`)
- **Initial flow guess** (`initialMdot`). Blank = "Auto (0.1 kg/s)" (1e-9 for
  rectangular and capillary channels). Warm start only, except a transient pipe
  with fluid inertia enabled, where it is the actual ṁ at t=0 (manual §6.5).
- **Component Type** (`branch-type-select`, `FieldSelect`), grouped as optgroups
  **Common**, **Advanced**, **Custom**. Choices: Common: Pipe, Valve, Orifice,
  Pump, Check Valve, Relief Valve, Flow Source, Rectangular Channel. Advanced:
  Dynamic Check Valve, Cavitating Venturi, Resistance, Bend, Area Change,
  Regulator, Heated Pipe, Capillary Channel. Custom: Pressure Drop Table
  (`dpTable`), Custom Resistance (`customResistance`), Local Component
  (`userComponent`). Source:
  `componentRegistry.ts` `BRANCH_COMPONENTS` [L]. `componentRegistry.ts` `migrateComponent`.
- Parameters per type, shown after the type. Full list: manual Appendix A. Notable
  widgets:
  - Pipe: length, diameter, roughness, elevation change; **Friction** selector
    `FrictionModeField`: Correlation (Swamee–Jain) or Constant f (`frictionFactor`;
    a separate mode because 0 means frictionless). **Tapered outlet** checkbox
    (`pipe-taper-toggle`) reveals **Outlet Diameter** (`diameterOut`, `TaperField`).
  - Heated pipe: UA, **Boiling model** (UA·ΔT only | Miropolskii film boiling).
  - Valves/orifices: area, discharge coeff `Cd`, position, etc.
  - Bend: diameter, angle, R/D, roughness.
  - Area change: area in, area out. Regulator: set pressure, max CdA, spring
    rate, etc. Cavitating venturi: throat geometry.
  - Rectangular channel: width, height, derived markers (`rect-channel-derived`)
    `ChannelGeometryFields`, `RectChannelFields`. Capillary channel: contact angles
    (top wall, sidewalls, bottom wall), surface tension, burst and capillary
    pressure overrides (`capillary-derived`), `CapillaryChannelFields`.
  - Pressure Drop Table (`dpTable`): K(Re) point grid (`KTableField`,
    `ktable-summary` shows point count, Re span, last K). **Make K depend on
    Reynolds** (`ktable-promote`, seeded flat) and **Replace with constant K**
    (`ktable-collapse`). Constant-K branch offers **+ Add diameter**
    (`custom-resistance-add-diameter`). `ui:kTablePanel`
  - Custom resistance: as above.
  - Local component (`userComponent`): parameters from the component; drift
    warning `user-component-drift` with **update from local library**
    (`user-component-update-local`). `ui:advancedComponents`, `ui:componentLibrary`.
- **Results** block (section 3.1).
- Taper, derived-value and pressure-drop hints state whether the endpoint areas
  feed acceleration and kinetic-energy terms.

**Conductor** (`conductor`): **Label**, **From** and **To** (filtered to endpoints
legal for the kind), **Kind** (Conduction / Convection / Radiation), then
kind-specific parameters:
- Conduction: conductivity k, area, length.
- Convection: heat-transfer **model editor** (section 3.7). Area.
- Radiation: emissivity, area, view factor.
- Tests: `ui:convectionModel`, `ui:propertyPanelGaps`.

**Subnetwork** (`group`): **Label**, position, member count, **Open Tab**
(`open-group-tab`), **Ungroup** (`ungroup-button`).

**Note** (`note`): **Text** (`note-text-input`), **X**, **Y**, **Width**,
**Height** (clear to fit-to-text), **Delete note** (`delete-note-button`).

### 3.4 Unit inputs and presets (`UnitInput.tsx`, `NumberField.tsx`, `units.ts`)
- Each quantity has a display unit from `unitPreferences` (21 kinds, e.g.
  pressure Pa / bar / psi, temperature K / °C / °F / °R, length m / mm / in,
  mass flow kg/s, kg/h, lb/s…). Edits are typed in display units and converted to
  SI on commit. Displayed values are converted from SI.
- Presets (`PRESETS`): **SI** (Pa, K, m, kg/s, W…), **Metric engineering** (bar,
  °C, mm, cm², L, kg/h, L/min, kW, cP…), **US customary** (psi, °F, in, …).
  Active preset derived from preferences; otherwise "Custom". `[S]`
- Unit select per quantity in Setup → Units (`unit-select-<kind>`). Preset
  buttons (`unit-preset-<name>`).
- `formatNumber` (6 significant digits, trailing zeros stripped), `formatValue`,
  `convertToSI` / `convertFromSI`, affine handling for temperature. `ui:units`, `ui:format` [L]
- Significant figures for results are separate (Results precision, section 7.3).
- Display preference is persisted (`fluids-network-units-v1`). Changing units
  converts displayed inputs and results (`net#10`). `ui:units`

### 3.5 Solid property specification (`SolidPropertyField.tsx`, `solidPropertyUi.ts`)
- Kinds: **cp** (specific heat) and **k** (conductivity), each with a mode:
  **Constant** | **Material** (catalogue with validity range shown inline,
  `solid-property-material`) | **Temperature table** (range min/max, `table-info`) |
  **Temperature equation** (`expression`, preview `expression-preview`, Range min/max
  fields) | **Time table** (`time-table-info`, only for time-varying boundary
  temperatures). Mode select `<prefix>-mode` aria "<label> specification mode".
  Error line `<prefix>-error`. `ui:solidPropertyField`, `ui:solidPropertyModes`, `ui:solidPropertyUi` [L]
- Material properties (`materialLabel`, `specValueAt`, `tableRangeK`,
  `specSummaryShort`, `specForMode`) [L].
- Material cp is a Wall heat-capacity option in sweeps as well (section 8).

### 3.6 Schedules (`ScheduleEditor.tsx`, `scheduleParse.ts`)
- Used by boundary pressure and temperature, and ambient temperature.
- Two-column grid: headers (`<testid>-head-x`, `-head-y`), rows with aria
  "<left> row N" / "<right> row N", **Remove row N** (aria), **+ add row**
  (`-add-row`). `Enter` commits the cell, moves to the next row's same column, or adds a row at the end.
- **Sort** rows by X ascending (`-sort`).
- **Paste** TSV or CSV from the clipboard (`-paste`), replacing the grid, or focus
  a cell and paste from there. Fallback textarea `-paste-fallback` "Paste schedule
  data" when clipboard access is refused.
- Warnings: X not monotonic (`-warning-monotonic`), duplicate X (`-warning-duplicates`).
- Sparkline preview (aria "<y> vs <x> preview") under the grid.
- Logic: `parseDelimited`, `parseScheduleText`, `cellsToSchedule`,
  `firstMonotonicViolation`, `hasDuplicateX` [L]. `ui:scheduleParse`. `rh` not covered directly.
- Schedules are excluded from multi-select bulk edits (section 3.2).

### 3.7 Convection model editor (`ConvectionModelEditor.tsx`, `convectionModelUi.ts`)
- Model select (`<prefix>-model`): **Specified h (constant or equation)**,
  **Dittus–Boelter**, **Miropolskii film boiling**, **Darr–Hartwig chilldown**,
  **TT-WF chilldown**. Each carries a short description and suitability warning
  (`<prefix>-warning`).
- Fields by model:
  - All: **Area**.
  - Specified h: **h** (number or `{ expr }` equation; `h-equation-error`,
    `h-help`), plus **h (fallback floor)**. Hint: wrap the equation in `max(…)`
    for a floor of your own.
  - Correlation models: **Correlation diameter** (`diameter-toggle` to derive or
    set), **Flow area (optional)**, **Axial position z** (or derived,
    `axial-position-derived`), **Inlet liquid Reynolds (optional)**.
  - Cryogenic models: **Segment length Δz**, **Front energy factor C_q (optional)**,
    **Rewet hysteresis ΔT_h (optional)**, **fluid-front** switch (`fluid-front`).
- Logic: `convectionModelOf`, `correlationForModel`, `convectionTypeForModel`,
  `classifyHEquation`, `specifiedHOf`, `parseParamsText` [L]. `ui:convectionModel` (935 lines).
- The `h` equation field uses the formula editor (section 3.8).

### 3.8 Formula fields (formula-bound values)
- Any numeric field can hold a formula (`NumberOrExpression` = number | `{ expr }`).
  Typed formulas need no `=`. Functions are browsable. `fch#8`
- Field widget `FormulaUnitInput.tsx`:
  - Value editor (the chip editor, below). Text toggle `plain-toggle` ("Text
    formula", "Edit the formula source as plain text"). Toggling back returns to
    chips. `fch#5,9`
  - **f(x)** button (`Browse formula options for <label>`, "Browse model values
    and functions; formula syntax is inserted automatically"). Opens the browser.
  - Preview line `preview` (resolved value with unit, `FormulaPreview`).
  - **Use resolved value** (`use-resolved`) replaces the formula with its literal.
  - Lines: `error`, `range-warning`, `parse-error`, `help` (`FORMULA_SCOPE_HELP`,
    `FORMULA_SEMANTICS_HELP`).
  - `fch#7` (Formula Options inserts a complete reference)
- **Chip editor** (`FormulaExpressionEditor.tsx`, ~1100 lines): references render as
  chips.
  - Committed references render as chips. Broken references warn but keep their
    source. `fch#1`
  - Autocomplete (`formula-suggestions`, aria "Formula suggestions", portaled
    outside the property panel, width 300, max height 264). Enter or Tab accepts,
    Escape closes, arrows move. Ctrl/Cmd+Space opens the menu. Insertion
    announces "Inserted <label>" (`-announce`). `fch#2,6`
  - Select a chip, then Backspace/Delete removes the whole chip atomically; undo
    restores it (Ctrl/Cmd+Z is blocked in the field so it cannot desync; store undo
    applies after commit). `fch#3`
  - Double-click explodes an invalid chip to raw source for repair. `fch#4`
  - Focus in a formula field hands focus to the Text modal where one is open. `fco#4`
- Completion logic (`formulaCompletion.ts`, ~1000 lines) [L]: tolerant lexer,
  catalogue by accessor. Accessors: `pipe('id')` (length, diameter, roughness,
  elevationChange, area, volume, surfaceArea), `heatedPipe` (pipe + ua,
  wallTemperature), `bend` (diameter, angle, rOverD, roughness, area), `branch`
  (stored numeric props), `node` (pressure, temperature, volume, heatInput,
  position.x/y/z), `conductor` (kind-specific, correlation.* leaves), `solid`
  (temperature, mass, heatInput, position), `reg('name')`. Helpers: circleArea,
  circleDiameter, cylinderVolume, cylinderArea. Builtins: min, max, sqrt, pi, etc.
  `applyFormulaCompletion`, `completionContext`, `formulaCatalogForConfig`. `ui:formulaCompletion`, `ui:formulaExpressionEditor`
- `formulaBinding.ts` [L]: `parseFormulaInput`, `expressionParseError`,
  `previewBoundField`, `isFormulaBound`. Resolution authority is core `paramBindings`.
- **Formula browser** (`FormulaBrowser.tsx`, `formula-browser`, aria "Formula
  options"): title "Build a formula", close (aria "Close formula options"), drag
  handle "Drag to move". Categories (`Formula option categories`): entity groups
  (nodes, branches, conductors, solids with their accessor properties, each row
  with a `value` tag), **Other branches**, **Geometry helpers**, **Math**. Clicking
  inserts the complete reference (no syntax assembly). Escape closes. The browser
  is anchored to its field and clamped to the viewport (`formulaBrowserLayout.ts`
  `anchoredPlacement`, `clampBrowserPosition`, `draggedPlacement`, width
  `formulaBrowserWidth`) [L]. `ui:formulaBrowserLayout`. `fch#7`, `fco#1`
- Shipped formula bindings show their resolved preview; edits and reverts work. `fco#1`

### 3.9 Shared inputs
- **NumberField** (`NumberField.tsx`): typed numeric input. Commit on blur or
  Enter. Escape reverts. Step per field. Used in Setup and properties. `[P]`
- **UnitInput** (`UnitInput.tsx`): value plus unit select for one quantity.
- **PickerMenu** (`PickerMenu.tsx`): generic popup list (Escape closes); used by
  the Plot channel picker and others. `[P]`
- **ConfirmDialog** (`ConfirmDialog.tsx`): `{title, message, acceptLabel, onAccept}`.
  Cancel and accept (`confirm-dialog-cancel`, `confirm-dialog-accept`). Escape
  cancels; Enter accepts; Tab trapped. Used for: Load file over dirty, Load example
  over dirty, Trust embedded component code, Open example link over existing work,
  Discard run / all runs. `[P]`, flow in section 10.

### 3.10 Component editor dialog (`ComponentEditorDialog.tsx`, `componentAuthoring.ts`)
- Authors a local user branch component: a `.component.js` file written to the
  library. `[P] dialog, [L] authoring`.
- Fields: **name** (stable key, letters/digits/dots/underscores/hyphens, `SAFE_KEY`),
  **label**, **description**, **version**, **Parameter definitions (JSON)** (array of
  `{name, label, unit, default, min, max}`, unknown keys rejected),
  **pressureDropBody** (returns Pa; args: mdot, rho, mu, t, area, params, fluid),
  **heatBody** (optional; returns heat rate W; empty omits `heat()`).
- Generated source preview (`Generated component source`); until the parameters
  are valid the preview says "Complete valid parameter JSON to preview the source."
- **Create component** (`Creating...` while saving). Errors show per field.
  Without the companion server: "Local component saving is unavailable. Run npm
  run serve." (see section 12). `ui:componentAuthoring`, `ui:componentLibrary`.
- Default template: "My K-factor", quadratic pressure loss with a loss coefficient K.
- Opened from the connection chooser (**+ Create custom component**). Its source is
  embedded into the model when the model is saved. `net#36`. Close button
  `Close component editor`. Escape and Tab trap.

---

## 4. Model views (text and table)

### 4.1 Dialog host (`ModelViewDialog.tsx`)
- Full-workspace modal, `model-view-dialog`, close (`model-view-dialog-close`,
  aria "Close <title>"). Escape closes, Tab trapped, focus restored on close. `[P]`
- Opened from the canvas rail (Text view, Table view). `StudioShell` owns it.

### 4.2 Model Text (`TextModelView.tsx`, `textModelSync.ts`)
- Full source editor over the lossless `.fn` text projection (`substrate/textProjection.ts`,
  `serializeText`, `parseText`). Strict, never throws. Keys stay local until applied.
  `TextModelView` `model-text-view` ("Model Text"). `ui:modelText`, `ui:textModelSync`, `ui:examplesTextRoundTrip`.
- **Apply** (`text-model-apply`, Ctrl/Cmd+Enter). Valid text that parses and
  validates replaces the config as exactly ONE undo step. Formatting-only edits are
  no-ops for history. Invalid text is kept as the draft with line diagnostics; it
  never reaches the model. `[S]` `setModelText`.
- **Revert** (`text-model-revert`): discard unapplied edits, restore the applied text.
- Status pill (`text-model-status`), caret indicator (`text-model-caret`).
- **Text problems** region (`text-model-diagnostics`, aria "Text problems"), list
  per problem (`text-model-diagnostic-i`, aria "<severity> at line N: message").
- Selection sync both ways: diagram selection reveals its line in the text; text
  caret selects the entity on that line (`entityAtLine`, `selectionForCaretLine`,
  `revealTargetForSelection`). `net#37`, `net#38`
- Live announce region `text-model-announce`.
- Invariant: `modelText === serializeText(config)` except while an invalid draft is
  pending (`textDraft`, `textDiagnostics`). `[S]`

### 4.3 Model Table (`ModelTableView.tsx`)
- Tabular listing of every element. `model-table-view` ("Model table").
- Summary pills (`model-table-summary`): boundary fluid nodes, internal fluid nodes,
  branches, solid/ambient nodes, thermal conductors, subnetworks. Disconnected
  pill (`model-table-disconnected`, "Nodes not referenced by any branch or
  conductor"). Validation pill (`model-table-validation`).
- Search (`model-table-search`, "Filter by name, id, type…", aria "Filter model
  tables") filters all sections.
- Sections, each with a count in the title: **Fluid Nodes**, **Branches**,
  **Solid Nodes**, **Conductors**, **Notes** (searchable).
- Columns are sortable (click or Enter on the header; `aria-sort`). Formula cells
  show their expression with title "Formula: <expr> — edit in the property panel".
  Empty cells show "—".
- Row open button `mt-open-<id>`, title "Select and edit full node properties in
  the property panel" (branches: "…full component parameters…"). Selects the element.
- CSV download per table (`<testid>-csv`, title "Download table as CSV with
  provenance header (displayed units)"). `ui:csv` [L]. `ui:csv`.
- `ModelTableView` is presentation; sorting and filtering are [L] in practice (kept in the component).

---

## 5. Setup (Setup tab, `components/ConfigurationView.tsx`)

- Workspace tab `config-tab`. Sections (`SETTINGS_TABS`, `settingsTabs.ts` [L]):
  `settings-tab-<id>` in a tablist aria "Settings sections". Landing section
  **Solver** (`settingsTab` in store). Leaving the tab resets to Solver. `set#1` [S]
- Edits belong to the active variant (recorded as a patch). Manual §6.6.

### 5.1 Solver
- **Suggested solver settings** card (`suggested-settings`, aria "Suggested solver
  settings", `SuggestedSettings.tsx`, `apply` button). Shows rationale from
  `core` `suggestSolverSettings`. Never applied silently. `[L]` (core advisor) `[P]`
- **Mode** (`settings-mode`): Steady / Transient.
- **Tolerance** (NumberField, step 1e-9), **Max Iterations**, **Relaxation** (0.9 default).
- Transient only. **Time stepping** (`settings-time-stepping`): **Fixed dt** or
  **Adaptive**.
  - Fixed: **Time Step** (dt), **End Time**.
  - Adaptive: **Min dt**, **Max dt**, **Initial dt**, **Relative tolerance**,
    **Safety factor**, **Absolute pressure tolerance**, **Absolute temperature
    tolerance**.
  - Steady mode shows `settings-stepping-na` note instead.
- **Advanced numerics** disclosure (`settings-numerics-toggle`, "Newton strategy"):
  - **Steady solver** (`settings-steady-solver`): pseudo-transient continuation
    (PTC) or Direct Newton (steady only).
  - **Globalization** (`settings-globalization`): trust region or line search.
  - **Jacobian** (`settings-jacobian`): Hybrid analytic/FD (default) or Finite
    difference.
  - **Re-certify after coupling** (`settings-certify-after-coupling`, experimental).
- Defaults (`defaultConfig`): mode steady, tolerance 1e-6, maxIterations 200,
  relaxation 0.9. Accepting a default leaves the key out of the saved model
  (`set#3`). Advanced numerics and closure constants persist (`set#4`). `[S]`

### 5.2 Physics
- **Compressible formulation** section. Toggles: **Momentum flux**
  (`settings-momentum-flux`, adds the convective-acceleration term),
  **Kinetic energy** (`settings-kinetic-energy`, switches branch transport to
  stagnation enthalpy). Together they make the network quasi-1-D.
- Formulation summary (`settings-formulation-summary`) names the selected
  formulation.
- **Momentum-flux scheme** (`settings-momentum-scheme`): Limited upwind (default)
  or Central. Disabled until momentum flux is on.
- **Transonic handling** (`settings-transonic-admissibility`): Second-law
  admissibility audit, on by default; enabled only for the steady central-scheme case.
- **Closure calibration** disclosure (`settings-closure-toggle`; summary "All
  published values" when none set):
  - Dittus–Boelter: Leading coefficient C, Reynolds exponent m, Prandtl exponent n.
  - Miropolskii: Leading coefficient, Reynolds exponent, Prandtl exponent, Y
    coefficient, Y density exponent, Y quality exponent.
  - Swamee–Jain: Leading coefficient, Roughness divisor, Reynolds coefficient,
    Reynolds exponent.
  - Solid cp scale (`cp scale`).
  - Each field shows its published default as the placeholder. Clearing a field
  returns to the published value. `ClosureParamGroup` [S] (`setClosureParam`
  drops empty groups so an unspecified config stays bit-identical). Solver numerics
  are not reachable from here (`core/closureParams.ts`). `set#2`, `set#4`. `ui:settingsPhysics`.

### 5.3 Fluids
- **Roster**: the default fluid is the first card. **+ Add fluid**
  (`named-fluid-add`) appends a named isolated continuum (`nextNamedFluidName`:
  `fluid2`, `fluid3`…). `[S]` `setNamedFluid`, `renameNamedFluid`, `removeNamedFluid`
  (node references fall back to the default; deleting the last removes the map).
- Each card (default or named) has the same editor: **name** (`Name of fluid <x>`,
  renaming in one undoable edit), **Delete <x>** (named only).
- Model select: **Incompressible**, **Ideal Gas**, **Expandable Liquid**, **Real
  fluid (CoolProp)**.
- Non-real models: **Preset** (Water, Air, Water Expandable; shown read-only) or
  **Custom**, which seeds the preset constants into editable fields: rho, mu, cp
  plus model-specific ones (beta; R, gamma). Arbitrary extra keys allowed.
  `FluidSpecEditor`, `fluidParamDefs`, `presetParams`. `[S]` + `[L]` for defaults.
- Real fluid: **CataloguePickerFields** (`fc#1-3`):
  - Searchable list of the 124 HEOS fluids. Favorites first (optgroup
    "Favorites"): Nitrogen, Oxygen, Hydrogen, ParaHydrogen, Helium, Methane,
    CarbonDioxide, Water, NitrousOxide, with display labels (formula suffixes).
  - Search by name, alias, or CAS.
  - Options marked: no-transport fluids are flagged and invalid when selected
    (`fc#3`). A saved unknown fluid renders as a visible invalid value (`fc#4`).
  - `fluidCatalogue` data in `crates/heos`/`core/fluids/fluidCatalogue.ts`.
- Fluid params read-only summary or inline number editor (`InlineNumberEditor`,
  `FluidParamsReadOnly`, `FluidParamsEditor`).
- Advanced JSON for fluid params is not exposed here.
- `fluidsUi.ts` [L]: `fluidSpecLabel`, `namedFluidNames`, `defaultFluidLabel`,
  `nextNamedFluidName`, `fluidsSummary`.
- Fluid init failure appears as the toolbar pill (section 1.4). `ui:namedFluidsUi`, `ui:settingsFluidPicker`.

### 5.4 Species
- **Species transport** toggle (`species-enable` / `species-disable`). Only for a
  single ideal-gas continuum; the tab explains when a network cannot support it.
- **Species roster** table (`species-table`): name (`Name of species N`), molecular
  weight. Row remove (`Remove <name>`), **+ add species** (`species-add`).
- Optional whole-column properties: **specific heat**, **formation enthalpy**,
  **viscosity** (whole-column because the solver rejects ragged sets).
- **Reactions** (`reactions-empty` when none): Arrhenius reactions. Stoichiometry
  is per declared species (reactant/product selects, aria "Reactant <name> in
  reaction N"). Each card shows its equation as it is built. Fields: **Pre-exponential A**,
  **Temperature exponent b**, **Activation energy Ea**, **Heat of reaction**. Add
  (`reaction-add`) and remove (`Remove reaction N`).
- Removing the last species removes the block. Node mass fractions naming a removed
  species are cleaned up. `updateSpecies` [S]. `ui:speciesEditor`.

### 5.5 Units
- Presets (`unit-preset-<name>`) and per-quantity selects (`unit-select-<kind>`,
  21 rows labelled by `QUANTITY_LABELS`). Section 3.4. `ui:units`, `ui:settingsTabs`

### 5.6 Extensibility
- Three JSON editors (`AdvancedJsonEditor`): **Registers** (object of finite
  numbers), **Logic Rules** (JSON array), **Controllers** (JSON array). Each has a
  label `<label> JSON`, **Apply <label>** button, error text, and help text.
  Draft follows the model when not dirty. Parsing via `parseAdvancedConfigJson` [L]
  (`settingsJson.ts`). `ui:settingsJson`. Store `updateAdvancedSection` [S].
- Live formatted JSON of the current section; invalid draft keeps the error and
  does not write to the model.

### 5.7 Setup-related validation
- Invalid entries show a per-field error. Structural issues appear in the
  health pill (section 1.6), not as a modal.

---

## 6. Running

### 6.1 Run controller (`runController.ts`)
- `startRun()`: guards and sequence. [S for sequence, I for the worker]
  1. Refused if a sweep is running (`useSweepStore.isRunning()`).
  2. `beginPreparation("run")`: a second start while preparing is refused.
  3. Clear displayed result, diary, live result, validation errors, progress, time index.
  4. Capture **owner** = `{variantId, documentToken}` at the same instant as the
     config snapshot. Completion files the run under what it STARTED from.
  5. `prepareRunConfig` (preflight, section 6.2). Failure → validation errors,
     status `error`, no diary.
  6. Status `running`. `flushSync` so Cancel is in the DOM before the worker can finish.
  7. `createRunDiarySession(cloned)`. Diary collector is created only after the
     validated snapshot exists.
  8. `client.run(cloned, mode, callbacks)`.
- Callbacks:
  - `onStatusChange` → `runStatus` (`idle`, `loadingFluids`, `running`, `done`,
    `error`, `cancelled`).
  - `onProgress` → `runProgress` and the diary session.
  - `onLiveResult` → `liveResult` (transient charts update during the run).
  - `onDone`: finalize diary. If cancelled, set `cancelled` and the partial diary,
    and do NOT create a RunRecord. Otherwise: if the document token changed
    (model replaced mid-solve), drop the result. If the active variant is still
    the owner, display the result. Always `pushRunRecord` under the owner variant.
  - `onError`: finalize the partial error diary. CoolProp init errors go to the
    fluid channel (`fluidError`); others to `validationErrors`.
  - Rejections (thrown) are finalised the same way; cancelled vs error.
- `cancelRun()`: request cancel on the session, then `client.cancel()`.

### 6.2 Preflight (`runPreflight.ts`, shared with sweeps) [L + I]
The one gate every solve passes through:
1. Refresh the local component library (best effort; no server = empty library).
2. Trust: every embedded component whose source differs from the local copy must
   be user-approved (`isComponentSourceTrusted`, hash-based), unless its source
   ships with a bundled example. Otherwise: "Run blocked: embedded component code
   is not trusted (<keys>). Load the model file and approve its component code
   before running."
3. Local components referenced but not embedded: embedded into the clone (manual
   runs) or reported as an error (sweeps: "is not embedded in the model. Embed it
   from the component library before sweeping.").
4. `validateNetwork` on the clone. Input is never mutated.

### 6.3 Worker protocol (`workerProtocol.ts`, `workerClient.ts`, `solverWorker.ts`) [I]
- Main → worker: `{type:"run", config, mode}`.
- Worker → main: `ready`, `coolpropLoading`, `progress` (payload kind `steady` with
  `iteration`, `residual`, or kind `transient` with `step`, `totalSteps?`, `time`,
  `endTime`, `dt?`, `partial`), `done` (`result`), `error` (`message`). Malformed
  messages are rejected (`parseWorkerToMainMessage`).
- One Worker per solve. Terminated on settle. Cancel terminates and respawns.
- CoolProp is loaded inside the worker on demand (not on the main thread).
- `ui:workerProtocol`, `ui:workerClient`, `ui:solverWorker`, `ui:runController`,
  `ui:runPreflight`.
- Rust port note: replace the Worker with a thread + channel. Cancel must still
  be a hard stop (the solve loop cannot poll a message), so use a discardable
  thread or an atomic flag checked by the solver.

### 6.4 Progress and status presentation
- Toolbar: transient progress bar with `t`, `endTime`, `dt`. Steady: `Iter n · residual r`.
- Results view banner while running steady: `steady-running` ("Running steady
  solve…", `Iter n | Residual r.rr e±x`).
- Live transient charts update as steps complete (`net#19,20,21`).
- Long run keeps the UI responsive; progress updates do not block the canvas (`net#19`).
- Cancel keeps partial data (`net#20`): cancelled banner (section 7.1) and partial
  diary, no RunRecord.

### 6.5 Diary during a run
- `runDiarySession.ts` [L]: collects progress and events, produces a `RunDiary` at
  the end. Final outcome `RunDiaryFinalOutcome`: completed or cancelled.
  Preflight failures never produce a diary. `ui:runDiarySession`.

---

## 7. Results (Results tab, `components/ResultsPanel.tsx`, plots and channels)

### 7.1 Results view structure
- Scroll container `results-view` with a hidden h1 "Analysis".
- Banners, in order (above everything):
  - Error (`results-error-banner`, role alert): "Run failed — <first error>" or
    "The run failed before producing results."
  - Stale (`results-stale-banner`): "Results are from an earlier model state.
    Rerun before using these values for a design decision." Shown only when a
    final result is displayed and stale.
  - Cancelled (`cancelled-banner`): "Cancelled at t = X s — showing partial data",
    or "Cancelled before completion — the solver diary holds the partial evidence."
  - Steady running (`steady-running`, `role=status`).
- Empty state (no result and not running): the Solver diary (if any), the Run
  history (if any) and one line: "Select a past run to review it, or run the model
  again." or "Run a simulation to see results".
- Populated state: channel explorer (7.2), then disclosures (`AnalysisDisclosure`,
  each with a header toggle, title and optional badge; open state in the view):
  **Run details** (`summary`), **Result tables** or **Final-state tables** (`final`),
  **Solver diary** (`diary`, badge = digest), **Run history** (`runs`, badge = count).
- Run title (the run selector): see 7.2.

### 7.2 Channel explorer and plots (`ChannelExplorer.tsx`, `ResultPlots.tsx`, `PlotChannelPicker.tsx`)
- Header `channel-explorer`: **run title dropdown** (`run-title-select`): "Latest
  run" plus each recorded run. Title shows run name (`run-title`), outcome badge
  (`run-title-outcome`), detail (`run-title-detail`: iterations or steps), partial
  pill (`run-title-partial`), baseline pill (`run-title-baseline`), status
  (`run-title-status`: stale). Live pill (`channel-explorer-live`) while a transient run streams.
- Stale marker `channel-explorer-stale`. Empty state `channel-explorer-empty`:
  "Run a simulation to plot its channels." or "This result carries no numeric
  channels."
- Export buttons: **Export CSV** (`channel-explorer-export-csv`, this plot's
  channels with provenance), **Export all** (`channel-explorer-export-all-csv`, every
  result channel). Status line `channel-explorer-status`. `ui:channelContext`,
  `ui:channelExplorerComponent`.
- **Plots** (`result-plots`, aria "Plots"): one plot per tab.
  - Tabs `plot-tab-<id>` with title "<name> — double-click to rename". Double-click
    renames (`plot-rename`, aria "Plot name", Enter commits, Escape cancels).
    Close `plot-close-<id>` (aria "Close <name>"). **+ Plot** (`plot-add`, "New plot").
  - A new plot is empty. Nothing is pre-selected. Plots survive leaving the tab
    (store). Cleared when a different model is loaded. `ana#6`, `ui:resultPlots`. [S]
  - **X axis** select (`plot-x-axis`). Options (`X_AXES`):
    **Time** (transient only), **Station along path** (needs a path),
    **Position X / Y / Z** (metres), **Element order** (always available).
  - **Path** select (`plot-path`) when station-along-path is chosen. Offers every
    route the flow supports (one per outlet of a tee, one per stream of a
    counterflow pair, or a closed loop). Max 12 flow paths (`MAX_FLOW_PATHS`). `flowPath.ts` [L]
  - Axis semantics: on Time, a channel is a series (one line per element). On
    other axes, a channel is a point and the element varies along the axis.
    Channels group into one line per quantity with their own scale.
  - Span quantities (mass flow, pressure drop) draw as stairs on spatial axes
    (`stairs` series option).
  - Unresolved elements are named and left out, never placed at zero
    (`plot-unresolved`, "None of these channels resolve on this axis."; "No flow
    path to plot along: this result carries no mass flow. Choose another x axis.").
    `plot-skipped-note`, `plot-ordinal-note` (station index when lengths are missing).
  - Cap notes: `plot-cap-note` (max 40 channels per plot, `PLOT_CHANNEL_CAP`).
  - Empty plot: `plot-no-channels`.
  - Compare row (`plot-compare`, label "Results"): primary run (`plot-compare-primary`),
    overlay chips (`plot-compare-chip-<id>`, `plot-compare-remove-<id>`, aria "Stop
    comparing <run>"), **+ Compare run…** (`plot-compare-add`, "Overlay another run's
    values for these same channels"). Max 4 runs (`PLOT_COMPARE_CAP`). Note
    `plot-compare-note`. Overlays are dashed and keep the mirrored channel's colour,
    labelled with their run. Each overlay resolves against its own captured
    config and is interpolated onto the axis (no extrapolation, no sample-index
    alignment). A pinned baseline is overlaid on every plot automatically.
    `resultPlots.ts` (`compareRunIds`, `toggleCompareRun`, `togglePlotChannel`,
    `addPlotChannels`, `setPlotChannels`, `derivePlotName`, `newPlot`) [L].
    `plotSeries.ts` (`buildPlotData`, `resampleOnto`) [L]. `ui:plotSeries`, `ui:resultPlots`.
- **Channel picker** (`plot-channel-picker`, `PlotChannelPicker.tsx`):
  - **Plotted** block at the top: each plotted channel with value and an **×**
    (`plotted-channel-<key>`, title "… remove from this plot"). **Clear**
    (`plot-channel-clear`, "Remove every channel from this plot").
  - Search (`plot-channel-search`, "Search channels…"), filter select (aria "Filter
    by element type": All types, Fluid nodes, Branches, Solid nodes, Conductors),
    sort select (Quantity | Element).
  - Each row: value in display units and the element's canvas glyph. Click adds or
    removes and selects that element in the model (`plot-channel-<key>`).
  - **Preset** (`plot-channel-preset`, "or plot a whole set…"): fills the plot with a
    family. Presets (`CHANNEL_VIEW_PRESETS`, 13): Node pressure; Node & solid
    temperature; Branch mass flow; Conductor heat rate; Node density; Branch
    velocity / ΔP / Reynolds; Branch Mach / mass flux / dynamic pressure; Node
    enthalpy & internal energy; Node transport & thermodynamic properties;
    Conductor heat flux; Conductor heat transfer coefficient; Node gas volume;
    Quality / front / wetted fractions. Each has a mode (steady, transient or both)
    and is offered only when the inventory has its channels.
  - Overflow note `plot-channel-overflow` when the list is clipped. Empty list
    `plot-channel-empty`.
  - Logic: `channels.ts` (`listChannels`, `filterChannels`, `groupChannelsByQuantity`,
    `resolveChannel`, `makeChannelId`, `parseChannelKey`, `defaultChannels`
    (`DEFAULT_CHANNEL_LIMIT` 8)) and `channelViews.ts` (`channelViewPreset`,
    `presetChannels`, `displayChannelSet`, `aggregateChartSeries`, `AGGREGATE_SERIES_CAP` 40) [L].
    `ui:channels`, `ui:channelViews`, `ui:channelExplorer`.

### 7.3 Interactive chart (`InteractiveChart.tsx`, `chartMath.ts`)
- SVG chart per plot. Series with colour (`seriesColor`, `assignSeriesColors`,
  stable hash from id), dashed or lower-opacity overlays, stairs option.
- **Legend** (`chart-legend-item-<id>`): click toggles a series. **Show all**
  and **Hide all** buttons. **Locate <label> on the diagram**
  (`chart-legend-locate-<id>`) selects that element and moves to the canvas.
- **Tooltip** (`chart-tooltip`): nearest sample to the pointer at the cursor
  position, showing values in display units.
- **Click** sets the cursor (time index on transient, sample otherwise).
- **Drag-select** zooms the x domain. **Double-click** or **Reset zoom**
  (`chart-reset-zoom`) returns to full range.
- Keyboard: ArrowLeft/ArrowRight step the cursor one sample; Home/End jump to
  first/last (focused chart).
- Y axis: nice ticks (`niceTicks`, `MAX_TICKS` 100, `dedupeTicks`), unit label
  (`<prefix>-y-axis-label`), scale chosen by `resolveScale` (engineering prefixes
  when the range warrants it).
- **Exports** (`<prefix>-export-*`):
  - **PNG** 2x dark (`-export-png`, "Download PNG (2x, dark, with legend + provenance)").
  - **PNG** 2x light for reports (`-export-png-light`).
  - **SVG** (`-export-svg`, with legend and provenance).
  - **CSV** (`-export-csv`, visible series, display units, provenance header).
  - Provenance footer on every export (`provenanceFooter`, `provenanceCommentLines`).
- Chart math `chartMath.ts` [L]: `niceTicks`, `dedupeTicks`, `clampDomain`,
  `formatNumber`, `formatValue`, `assignSeriesColors`. `ui:chartMath`.
- `resultPlots.ts`/`plotSeries.ts` build the data [L].
- Transient time cursor and the scrubber stay in sync (`timeIndex` [S]).
- `ui:chartMath`, `ana#3-5`.

### 7.4 Run details (`ResultsPanel.tsx` `RunSummary`, `PrecisionSelector`)
- **Precision** (`results-precision`): sig figs 3, 4, 5, 6 (`btn--choice`
  toggles, aria-pressed). Default 4. Persisted (`fluids-network-sigfigs-v1`). `[S]`
  `setResultSigFigs`. Applies to all result tables.
- **Run Summary**: Mode, Converged, Iterations (steady), Residual (steady), Steps,
  Accepted, Rejected, dt range, dtMin hits, Fluid (`fluidsSummary`), Time unit (transient).
- **Download CSV** (`download-timeseries-csv`): time plus every node pressure and
  temperature plus every branch mass flow as one CSV (display units, captured-config provenance). Transient only.

### 7.5 Result tables (`SteadyTables`, `TransientFinalState`, `ResultTable`)
- Steady **Nodes**: Name, ID, Pressure (`p`), Temperature (`t`), Density (`d`),
  plus the Δ baseline columns when a baseline is pinned.
- Steady **Branches**: Name, ID, Mass flow (`mdot`), Velocity (`v`), ΔP (`dp`), Re (`re`).
- Steady **Solid Nodes**: Name, ID, Temperature (`t`).
- Steady **Conductors**: Name, ID, Heat Rate (`q`).
- Transient **Final State** tables use the same column sets at the final time.
- Each table: sortable headers (`aria-sort`, Enter/click toggles), copy CSV
  (`<testid>-copy-csv`, "Copy table as CSV with provenance header (displayed
  units)"), download CSV (`<testid>-csv`), row testids, cell title tooltips.
- Baseline delta columns: "Δ<header> (<unit>)" with a note `baseline-delta-note`
  when a baseline is pinned. Logic in `ResultsPanel.tsx`; store support in `ui:storeActions`.
- Units follow display preferences; significant figures follow the Precision
  selector. `ana#…`, `net#26` (table results), `net#30` (Model Table).
- Helper `useLabelMap`: names per element id. `ui:resultFindings` (for findings below).

### 7.6 Findings strip (`FindingsStrip.tsx`, `core/resultFindings.ts`)
- Under the plot (`findings-strip`, list). Deterministic readings of the solved
  result, shown only when there is something to say:
  - **Reverse flow** (`reverse-flow`): branches running backwards.
  - **Sonic flow** or **Near-sonic flow** (`near-sonic`): reports the worst Mach number.
  - **Dominant loss** (`dominant-loss`): the component taking the largest share of the pressure drop.
  - **Mass does not balance** (`mass-imbalance`): steady junction imbalance.
  - **Solver advisory** (solver-raised advisories).
- Each finding has `finding-<id>`, its numbers, and **Select <id> on the diagram**
  (`finding-select-<id>`) which selects the element. Convergence and staleness are
  NOT findings (they are run metadata).
- `resultFindings.ts` [L]. `ui:resultFindings`. Manual §6.8 Findings.

### 7.7 Selection inspect plot
- See 2.13. Result values for one element, from the captured result. `[L]` selectionInspect, `[P]` panel.

### 7.8 Solver diary (`ConvergenceDiarySection.tsx`, `convergenceDiary.ts`, `diaryPresentation.ts`)
- Section `solver-diary` (in Results and in Run history). Header: outcome badge
  (`solver-diary-outcome`), digest (`solver-diary-digest`), meta
  (`solver-diary-meta`: accounting text, partial marker `solver-diary-partial`).
- Empty state `solver-diary-empty`.
- Events list (`solver-diary-events`, each `solver-diary-event`). Consecutive
  repeats fold into one entry: "Occurred N times".
- Collapsed to the first 5 (`DIARY_COLLAPSED_COUNT`). **Show all N events** / **Show fewer**
  (`solver-diary-toggle`, `solver-diary-hidden` for the hidden count).
- Export: **Download JSON** (`solver-diary-download-json`, versioned payload with
  provenance, `DIARY_VERSION` 1) and **Download text** (`solver-diary-download-text`).
  File name `<run>-diary-<configHash8>.json|txt` (`diaryExportFilename`).
- Logic [L]: `createDiaryCollector`, `buildDiaryFromResult`, `diaryToJson`,
  `diaryToText`, `sanitizeDiaryText`, `diaryTimelineSlice`, `diaryOutcomeTone`,
  `diarySeverityCounts`, `diaryIndicator`, `buildDiaryJsonExport`,
  `buildDiaryTextExport`. Caps: 200 events (`DIARY_EVENT_CAP`), 240-char messages
  (`DIARY_MESSAGE_CAP`). `ui:convergenceDiary` (762 lines), `ui:diaryPresentation`,
  `ui:convergenceDiarySection`.
- Event kinds (`DiaryEventKind`): lifecycle: `runStart`, `runFinish`,
  `progressMilestone` (transient at 25/50/75%), `finalEvidenceOnly`. Convergence:
  `residualDecade`, `residualStall` (10 samples, improvement factor 0.5),
  `residualRebound` (×10), `residualNonFinite`. Time stepping: `dtObservation`,
  `rejectedSteps`, `dtMinHits`, `accuracyLimited`, `stepResidualHigh`.
- Outcomes: `running`, `converged`, `notConverged`, `aborted`, `userTerminated`,
  `stoppedShort`, `cancelled`, `error`. Severities: info, notice, warning.
- The diary of a cancelled or errored run is kept without a RunRecord (`setResultDiary`). `dia#3`.
- Diary on a history run: jump from the run row (`run-history-diary`). `dia#1`.
- `dia#1` (steady: exports with provenance and run context), `dia#2` (long adaptive:
  collapsed window, Show all/fewer, warning entries), `dia#3` (cancel mid-run:
  partial cancelled diary, sensible export name), `dia#4` (sweep variant diary and promotion).

### 7.9 Run history panel (`RunHistoryPanel.tsx`, `runHistory.ts`)
- Section `run-history`, title "Run history". Each item `run-history-item`:
  - Name, editable in place (`run-history-name`, aria "Run name"; default "Run N").
  - Summary, mode, variant name (from `variantId`), timestamp, config hash in title.
  - **View** (`run-history-view`): "Show this run's results" / "Currently displayed".
  - **Diary** (`run-history-diary`, aria "Show solver diary for <name>: N events,
    M warnings"): opens the diary section.
  - **Pin baseline** (`pin-baseline`): "Pin as comparison baseline" / "Unpin
    baseline" (a gold star stays for the pin's life).
  - **Discard** (`run-history-delete`, aria "Discard <name>", title "Discard this
    run (records are immutable until discarded)"). Confirmation first. Not undoable.
- Baseline indicator (`baseline-indicator`, "Baseline pinned: <name>") and
  **Clear baseline** (`baseline-clear`).
- **Comparison CSV** (`comparison-csv`): current vs baseline with delta columns.
  Enabled only when both exist and are compatible. Otherwise title "Pin a baseline
  run to enable the comparison export".
- Compatibility (`checkRunCompatibility`) [L]: same mode, and a shared element
  basis (at least one shared node, and one shared branch when both have branches).
  Transient grids may differ (interpolated). Incompatible baselines are dropped.
- **Run cap**: 10 runs per variant (`RUN_HISTORY_CAP`). The oldest of that variant
  is dropped; a dropped baseline is cleared. `[S]` pushRunRecord. `ui:runHistory`.
- Runs are filed under the variant they STARTED under (switching variants does not
  move them). `ui:storeActions`, `ui:runHistory`, `ui:runsFile`. `net#31`, `ana#2`, `ana#7`.
- Pinned baseline overlays on every plot (7.2).

### 7.10 Provenance and staleness (`provenance.ts`)
- `configHash` = FNV-1a 64 of a canonical string of the hashable config. Positions,
  notes, array order are excluded by canonicalisation. `configSha256` for export
  headers (Web Crypto; null if unavailable). `settingsSummary`, `provenanceFooter`,
  `provenanceCommentLines`. [L] `ui:provenance`.
- A displayed result is stale when `resultStale` is set. Set by every edit
  (`commitConfig` default), undo, redo. Not set by notes or reorder (`stale:false`).
  On select or restore, staleness is judged against the run's own snapshot hash.
- Variant switch clears the displayed result (it belongs to the variant that made it). `[S]`
- Exports and diaries carry the config hash and run context in their headers.

### 7.11 Exports (complete list)
- Model: `.fn` text (Save). Results sidecar: `<name>.runs.json` (`openflume.runs/1`).
- Chart: PNG 2x dark, PNG 2x light, SVG, CSV (visible series).
- Channel explorer: CSV of this plot, CSV of all channels (provenance header).
- Time series: one CSV of t + node p/T + branch ṁ (`download-timeseries-csv`).
- Tables: CSV download and copy CSV (provenance header, display units).
- Run history: comparison CSV (current vs baseline).
- Diary: JSON (versioned) and plain text.
- Sweep: one-row-per-variant CSV (`sweep-export-csv`).
- Model Table: per-table CSV.
- All CSV via `csv.ts` (`csvCell`, `csvRow`, `csvCommentValue`) [L]; `channelContext.ts`
  `buildChannelsCsv`, `channelsExportFilename` [L]. `ui:csv`.

---

## 8. Parameter sweeps (Sweep tab, `components/SweepPanel.tsx`, `sweep/*`)

### 8.1 Session model
- Session-only. Jobs are never written to the model, the text buffer, undo, autosave
  or browser storage. Note at top `sweep-session-note`. `[S]` `sweep/store.ts`.
- A job snapshots the config at creation (`createSweepJob` structuredClones it).
  Later edits raise a staleness banner (`sweep-stale-banner`), not a silent change.
- Strictly sequential, concurrency 1, through the shared solver worker client
  (`sweep/runner.ts` `runSolveQueue`, `sweepSolveUnits`) [I+L]. Variant failure is
  recorded and the sweep continues.
- Job status (`SolveJobStatus`): pending → running → completed | failed | cancelled.
  A job with ≥1 failed variant is `failed`. Variant status (`SweepVariantStatus`):
  pending | running | completed | failed | cancelled.
- A running sweep locks manual Run in the toolbar (section 6). `[S]`

### 8.2 Define a sweep (`sweep-panel`)
- **Sweep target** (`sweep-target`): grouped list. Groups: settings, fluid nodes,
  solid nodes, branches, conductors. Filter box (`sweep-target-search`,
  "Type to filter…"). Empty state `sweep-no-targets`. Preselects the first editable
  target. `uiPolicy.ts` [L], `targets.ts` `listSweepTargets` [L].
- Settings targets: dt and endTime (transient only, offered only when present),
  tolerance, relaxation.
- Fluid node targets: pressure, temperature, volume, heatInput.
- Solid node targets: temperature, mass, heatInput, cp (plus **cp material** option).
- Branch and conductor targets: the component's numeric fields and option fields.
- Numeric axis: **Start** (`label="Start"`), **End**, **Variants** (count 1–25,
  default 5, integer). Linear spacing, inclusive. Default range from the current value
  (`defaultSweepRange`). Target hint `sweep-target-hint`.
- Option axis (categorical): a fieldset **Options** (`sweep-options`) with a
  checkbox per option (`sweep-option-<id>`), a **current** badge for the present
  value, at least one option, at most 25. Options include: heat-transfer model
  (Dittus–Boelter, Miropolskii film boiling, Darr–Hartwig, two-temperature /
  wetted fraction, specified h equation), cp material, k material, fluid inertia,
  boiling model, extrapolation (Clamp | Linear), fluid-front gate.
- Values are config-native SI regardless of display preset (manual §6.9).
- Values preview `sweep-values-preview`.
- Validation: `sweep-definition-errors` (structural: endpoints finite; count integer
  in 1..25; unsupported spacing; option sweeps need ≥1 option, ≤25, unique),
  `sweep-invalid-values` (per-variant `validateNetwork` messages), and
  `sweep-form-incomplete` (missing target, start, end or count). Blocked
  definitions create no job. `swp#2`. Logic: `validateSweepDefinition`,
  `sweepPoints`, `linspace`, `materializeSweepVariants`, `checkSweepOptions` [L].
- Buttons: **Run Sweep** (`sweep-run`: creates and starts), **Create** (`sweep-create`:
  defines without running), **New sweep** (`sweep-new`: reset to defaults).
  `sweep-busy-note` while a sweep runs, `sweep-notice` for messages.

### 8.3 Job list (`sweep-jobs`, `sweep-job`)
- Each job: toggle the variant table (`sweep-job-toggle`, "Show variant table" /
  "Hide variant table"), summary (`sweep-job-summary`: target, start, end, count,
  status pill `sweep-status`, duration, progress line `sweepProgressLine`).
- Controls: **Start** (`sweep-start`), **Cancel** (`sweep-cancel`, synchronous: the
  running and pending variants become cancelled; completed and failed keep results),
  **Rerun incomplete** (`sweep-rerun-incomplete`: failed, cancelled, unsolved reset
  to pending), **Rerun all** (`sweep-rerun-all`), **Discard** (`sweep-discard`,
  session list only), **Export CSV** (`sweep-export-csv`, one row per variant with
  provenance: base hash, target, start, end, count).
- Error line `sweep-job-error`. Progress `sweep-progress` with bar
  `sweep-progress-bar` ("Sweep variant progress").

### 8.4 Variant table (`sweep-variants-table`)
- Columns: `#`, Value (`sweep-variant-value-<i>`), Status, Converged
  (`sweep-variant-converged-<i>`), Solve detail (error text as title), Diary
  (`sweep-variant-diary-<i>`, events · warnings, title "Convergence diary captured
  during the variant's solve"), Peak |ṁ|, Pressure range, Temperature range,
  Duration, Actions.
- Row testid `sweep-variant-row`.
- **Promote** (`sweep-promote-<i>`) on completed rows: "Append this variant's
  result to Analysis run history and show it". Creates a saved variant named after
  the swept value with the swept field as its patch, files the run under it, and
  selects it (manual §6.9, §6.12). `swp#1`, `dia#4`. `[S]` `promoteVariant` → `createVariantFrom` + `pushRunRecord` + `selectRun`.
- Peak |ṁ|, pressure range, temperature range from `summarizeVariant` [L]
  (`sweep/summary.ts`). Duration `formatDurationMs`.
- Variant CSV `buildSweepCsv`, `sweepCsvFilename` [L].

### 8.5 Sweep logic reference (for the port)
- `sweep/types.ts`: targets, descriptors (numeric, option), definitions, variants,
  jobs, statuses. `SWEEP_MAX_VARIANTS` 25.
- `sweep/uiPolicy.ts`: target keys, group and filter, defaults (`DEFAULT_SWEEP_COUNT` 5),
  parse and format helpers, `formatVariantRow`, `sweepProgressLine`, `buildSweepCsv`.
- `sweep/variants.ts`: `SweepDefinitionError`, `linspace`, `sweepPoints`,
  `validateSweepDefinition`, `materializeSweepVariants` (deep-frozen variant
  configs), `createSweepJob`.
- `sweep/targets.ts`: target listing and resolution, `applySweepValue`.
- `sweep/store.ts`: `createSweepStore`, `useSweepStore`, cancel, rerun, promote.
- Tests: `ui:sweepUi`, `ui:sweepStore`, `ui:sweepTargets`, `ui:sweepVariants`, `ui:sweepSummary`. e2e `swp#1-3`.

---

## 9. Simulation variants

### 9.1 Model
- The file body is the implicit **Base** variant (`baseConfig`). Additional variants
  are sparse patches (`VariantSpec` {id, name, patch?}) stored in the file under
  `variants`. Patch = `diffVariant(base, config)`. Resolved config =
  `applyVariant(base, variant)`. Core `core/variants.ts`. `[L]`
- `activeVariantId` null = Base. `config` = resolved active variant. [S]

### 9.2 Editing semantics (store `commitConfig`)
- While a variant is active, edits are recorded into its patch; the base is
  untouched. Exception: the model **name** (`meta`) always edits the base.
- Invariant: the displayed config is what the file can reproduce (derived from the
  recorded patch, not trusted from the caller).
- Base active: the edit becomes the new base; the variant list carries across.
- Undo/redo covers variant create, rename, duplicate and delete (they push history).
- `ui:storeActions`, `ui:variants` (in `sweepVariants`), `ui:storeActions`.

### 9.3 Variant operations (store)
- **New variant from current** (`createVariant(name)`): seeds the patch from what is
  on screen, so creating while another is active branches from that one. Activates it.
- **Create variant from a config** (`createVariantFrom`): used by Promote.
- **Rename** (`renameVariant`): trims; empty or unchanged is ignored.
- **Duplicate** (`duplicateVariant`): copies the patch, name "<name> copy", activates the copy.
- **Delete** (`deleteVariant`): removes the variant and ALL its runs. If it was
  active, switches to Base and clears the displayed result. Selected and baseline
  run ids are cleared if they were removed.
- **Switch** (`setActiveVariant`): clears the displayed result and selected run,
  clears the stale flag, keeps the selection if it still exists, and bumps
  `configEpoch` (the canvas refits). Switching to the same id is a no-op.

### 9.4 Variant UI
- **Picker** (`variant-picker`, `VariantPicker.tsx`) at the top of the outline.
  Button title "Active simulation variant". Menu `variant-menu` ("Simulation variants").
  - Rows `variant-option-<id|base>`: the active variant and Base, each with a
    last-run marker (title "Last run converged" / "Last run did not converge").
  - Per row: **Duplicate** (`variant-duplicate-<id|base>`, "Duplicate"),
    **Rename** (`variant-rename-<id>`, inline input `variant-rename-input-<id>`,
    "Variant name"), **Delete** (`variant-delete-<id>`, "Delete this variant and its
    runs").
  - **New variant from current** (`variant-new`, input `variant-new-input`, "New
    variant name"). Enter commits, Escape cancels.
  - Changes count ("how many changes the variant carries") and overridden rows
    show **M** with the base value in the hover card (manual §6.12).
- **Toolbar pill** (`toolbar-variant`): shown only off Base; click opens the
  palette. Title "Editing a simulation variant — Ctrl+K to switch".
- `swp#5`, `stu#5` (variants: edits scoped to the active variant, runs tagged). `ui:sweepVariants`, `ui:storeActions`.

### 9.5 Runs and variants
- A run is filed under the variant that was active when it started (`owner`
  captured at start). Completion never files under a variant that became active
  later. `pushRunRecord` returns false (files nothing) if the owner was deleted.
- The run list shows the variant name per run. Baseline may come from another
  variant: that is how variants are compared (delta columns, dashed overlay).

---

## 10. Persistence, files and sessions

### 10.1 Browser storage keys (`utils.ts`, `runsFile.ts`, `componentLibrary.ts`) [I]
| Key | Content | Written when | Notes |
| --- | --- | --- | --- |
| `fluids-network-config-v1` | the whole FILE (`baseConfig`, including variants) as JSON | every config commit, undo, redo, New, Load, Example, variant ops | synchronous, no debounce (autosave) |
| `fluids-network-document-v1` | document token (session identity) | minted on first boot; replaced on New, Load, Example | keys the runs mirror and run completions |
| `fluids-network-runs-v1` | results mirror `openflume.runs/1` (runs + model hash + document token) | every change to run history; removed when empty | reattached only if the token and config hash match the autosave |
| `fluids-network-units-v1` | unit preferences JSON | unit change | |
| `fluids-network-sigfigs-v1` | result precision (int) | precision change | default 4 |
| `fluids-network-show-labels-v1` | `"1"`/`"0"` | labels toggle | default on |
| `fluids-network-canvas-visibility-v1` | canvas visibility JSON | view options | default all shown |
| `fluids-network-global-map-v1` | `"1"`/`"0"` | global map toggle | default expanded |
| `fluids-network-trusted-component-sources-v1` | JSON list of trusted source hashes | when user trusts embedded code | |

- Missing or unreadable values fall back to defaults. Read and write failures are caught
  in `utils.ts`.
- Restore on boot (`store.ts` top): config (normalised by `normalizeCanvasLayout`),
  runs (if the document token matches), newest restored run selected, staleness
  judged against its snapshot hash. `restoredSelection`. `ana`, `net#5`, `net#8`.
- `ui:storeActions`, `ui:runsFile`, `ui:units`, `ui:utils`.

### 10.2 `.fn` model file
- Text projection (`substrate/textProjection.ts`): line-oriented, lossless rendering
  of the canonical config. Strict parse, never throws, returns `ParseError[]` with
  line numbers. `MODEL_FILE_EXTENSION` `.fn`.
- **Save** (`toolbar-save`): refreshes the component library, embeds every
  referenced user component (`embedReferencedComponents`). If a referenced component
  is unavailable, the save is aborted with a validation error ("User component
  "<key>" is not embedded and is unavailable from the local component library.").
  Otherwise downloads `<safeFilename(name)>.fn` (`downloadModelText`, `modelFileName`)
  and, if runs exist, `<name>.runs.json`. Then `markSaved(hash)`: dirty clears only if
  the config is unchanged since the save snapshot. `[I]`
- Saves the FILE (base plus every variant), not just the resolved variant.
- `ui:textModelSync`, `ui:modelText`, `repeat#5` (round-trip).
- `net#6` (Save/Load round trip).

### 10.3 Load (`toolbar-load-trigger` → `toolbar-load-input`)
- Accepts `.fn` or `.json`. Content-sniffed: a runs sidecar (`isRunsFileText`,
  format `openflume.runs/1`) or a model file.
- **Runs sidecar**: `parseRunsFile` then `importRuns` (dedupe by id, sort by
  timestamp, `runSeq` = highest "Run N" seen). Attaches to the open model. Never asks
  for confirmation even when dirty. Parse failure → "Failed to load results: …".
- **Model file**: when dirty, asks "Loading "<file>" replaces the current network,
  which has unsaved changes." (accept "Load file"). Then `parseModelFile` (throws on
  malformed text; the current config is untouched: atomic). Then `validateNetwork`:
  errors are listed and the file is NOT loaded. Then the trust check (below). Then
  `setConfig`, clear validation, clear result, switch to the Model tab, `markSaved()`.
  A load failure shows "Failed to load file: …".
- **Trust check**: embedded components whose source differs from the local library
  copy and whose hash is not already trusted prompt "Trust embedded component code?"
  (accept "Trust and load"). The prompt lists each key and why ("differs from local
  code" / "not in the local library") and warns that component code runs during a solve.
  Accepting records the hashes.
- Loading is recorded as an undo step (`setConfig` pushes history) but it also clears runs and plots, so undoing a load restores the previous model WITHOUT its runs (see section 16). The `.fn` load replaces the session: new document token, cleared runs, cleared plots, cleared groups tabs, Model tab. `[S]` `clearedSession`.
- `ui:utils` (parse), `ui:componentLibrary`, `ui:textModelSync`. `net#6`, `stu#6`, `stu#7`.

### 10.4 New, Save and Load dialogs (summary)
- New, Load-over-dirty, Example-over-dirty, Trust, Discard: all use `ConfirmDialog`
  except New (see section 11.2: New has no dirty prompt).

### 10.5 Results discard
- Discard one run (outline × or run row ×) or all runs (outline Results header
  "Discard"). Confirmation names what will go (`runDiscard.ts` `confirmDiscardRun`,
  `confirmDiscardAllRuns`) [L]. Not undoable. Clears the storage mirror too. The
  model is never touched. `stu#7`, `ui:storeActions`.

### 10.6 Session state that survives reload vs not
- Survives reload: model (file incl. variants), runs (if same document), units,
  sig figs, label/visibility/global map preferences, trusted component hashes,
  document token.
- Does not survive: undo stack, plots, colour-by and pinned legend ranges, 3D
  camera, time index, sweeps, open group tabs, pending tools, command palette,
  settings section, selection, canvas viewport.

---

## 11. Examples, templates and links

### 11.1 Examples (`examples.ts`, toolbar `toolbar-examples`)
- Grouped dropdown (`exampleGroups`), 14 examples:
  - Verify-by-inspection: Sanity: orifice hand-calc.
  - Applications (8): Three-pipe junction; Tank blowdown; Water distribution
    network; Heated pipe with radiating wall (conjugate HT); Spacecraft radiator
    panel (ammonia loop heat pipe); LOX/RP-1 thruster (combustor); LOX/RP-1 thruster
    (transient startup); Capillary circuit (stop + trigger valve).
  - Benchmarks (3): Water-water counterflow heat exchanger; Entrapped-air line;
    Cryogenic line cooldown.
  - Extensibility (2): Extension: Cryo tank vent control (transient); LH2 tank no-vent fill.
- Choosing one: if the model is dirty, asks "Load the example "<name>"? The current
  network has unsaved changes that will be replaced." (accept "Load example").
  Otherwise loads immediately. `loadExample` is a session replacement: new
  document token, cleared runs, plots, groups; Model tab; `configEpoch` bump.
- Dropdown value resets to the placeholder "Examples ▾" after each choice.
- `net#2-3,16,18,25,26`, `rh#R3`, `rh#R4`. `ui:examples`, `ui:examplesTextRoundTrip`,
  `ui:sanity-examples`, `ui:gfssp-benchmarks`, `ui:nureth`, `ui:chilldown*`,
  `ui:cavitatingVenturi`, `ui:lh2StorageTank`, `ui:extensionAdvancedExample`.

### 11.2 New model (`NewModelDialog.tsx`, `problemTemplates.ts`)
- `new-model-dialog`, "Starting point" list. Default selection **Blank network**
  (accept calls `newNetwork`, the classic contract). Templates (`new-model-template-<id>`)
  seed a whole model via `newNetworkFrom(buildTemplateConfig(t))`:
  - Liquid distribution network (`liquid-network`).
  - Gas blowdown (`gas-blowdown`).
  - Heated pipe with wall (conjugate HT) (`conjugate-ht`).
  - Counterflow heat exchanger (`heat-exchanger`).
  - Cryogenic line chilldown (`cryo-chilldown`).
  - Thruster feed and combustor (`thruster-feed`).
- Accept button `confirm-dialog-accept`, cancel `confirm-dialog-cancel`. Escape
  closes, Tab trapped, focus restored to the trigger.
- **Observed gap**: New does NOT prompt when the model has unsaved changes. The
  dialog never reads `dirty`. Load and Example both do. Recorded as a finding in
  section 16.
- `stu#9`, `net#1` (New contract), `ui:problemTemplates`. [S] for `newNetwork`, `newNetworkFrom`.

### 11.3 Example and template data
- Each example is a `NetworkConfig` literal in `examples.ts` (~5500 lines). Test-only
  exports are NOT in the dropdown. `[L]` data.
- `problemTemplates.ts`: template metadata and `buildTemplateConfig` [L].

### 11.4 Example deep links (`exampleLink.ts`, `Toolbar.tsx`)
- URL fragment `#example=<slug>`. Slug = lowercase, `+` becomes ` plus `, other
  non-alphanumeric runs become `-`, trimmed (`exampleSlug`). `buildExampleUrl`
  builds one from a name (`exampleLinkHandledRef` makes it one-shot on startup).
- On startup: the fragment is cleared immediately (`history.replaceState`), so a
  reload does not re-apply it.
- Unknown slug: validation message `The link refers to an unknown example "<slug>".`.
  Model left alone.
- Known slug on an empty model: loads the example.
- Known slug over existing nodes: asks "Open example" ("Open the example "<name>"? It
  replaces the network currently in this browser. Save first if you want to keep
  it.", accept "Open").
- `exl#1-3`, `ui:exampleLink`.

---

## 12. Custom component library (companion server and local components)

### 12.1 Companion server (`scripts/serve.ts`, Node, localhost)
- Start: `npm run serve` (builds, then serves), or `npm run serve:dist` (serves an existing `dist/`).
- Serves the static build from `dist/` (SPA fallback for extension-less routes;
  realpath containment, symlink escapes refused).
- **Environment**: `PORT` (default **4174**; vite preview uses 4173), `HOST`
  (default **127.0.0.1**), `DIST_DIR` (default `<repo>/dist`), `LIBRARY_DIR` (default
  `<repo>/library/components`), `ALLOW_REMOTE_WRITES` (`1` re-enables creation on a
  non-loopback bind; default off there).
- **Endpoints**:
  - `GET /api/library` → `{ components: [{ path, source, modifiedAt }], warnings? }`.
    Read-only discovery of `*.component.js` files. `warnings` only when something
    was skipped.
  - `POST /api/library/components` with `Content-Type: application/json` and body
    `{ fileName, source }`. Writes `<fileName>.component.js` exclusively (`wx`),
    never overwrites. Responses: 200 created; 400 bad JSON, invalid fileName or
    source; 403 creation disabled on a non-loopback bind without
    `ALLOW_REMOTE_WRITES=1`; 405 other methods (with `Allow` header); 408 body read
    timed out; 409 already exists; 413 body over 256 KiB; 415 wrong Content-Type;
    500 generic (filesystem detail stays in the server log).
  - Everything else: GET/HEAD static files; others 405.
- **Limits**:
  - Library scan: 256 KiB per file (`MAX_COMPONENT_FILE_BYTES`), 256 components
    (`MAX_LIBRARY_COMPONENTS`), 4 MiB aggregate (`MAX_LIBRARY_TOTAL_BYTES`). Files
    skipped beyond these are reported in `warnings`.
  - Creation body: 256 KiB (`MAX_COMPONENT_BODY_BYTES`), read timeout **15 s**
    (`REQUEST_BODY_TIMEOUT_MS`).
  - fileName: slug only, lowercase letters/digits with single hyphens, ≤64 chars
    (`COMPONENT_FILE_NAME_PATTERN`, `MAX_COMPONENT_FILE_NAME_LENGTH`). No slashes,
    dots, or leading or trailing hyphens.
- Node built-ins only. Scripts under `scripts/__tests__/serve.test.ts` (not in `src/ui`).

### 12.2 Client (`componentLibrary.ts`) [I + L]
- `refreshComponentLibrary()` fetches `/api/library`, parses listings (`parseLocalComponent`),
  stores a snapshot (`getComponentLibrarySnapshot`, subscription, `useComponentLibrary`).
  Refreshed on demand (`force` from the refresh control) and before a save, run or chooser needs it.
- `createLocalComponent` posts a draft. Errors mapped to user text:
  - 409: "already exists" (name taken).
  - 404, 405, 501: "Local component saving is unavailable. Run npm run serve." (no companion server).
  - Other: server detail or "Could not save component (HTTP <status>)."
  - Network failure: "Local component saving is unavailable. Run npm run serve. (<error>)".
- `componentSourceHash` (FNV-1a 64 of the source, display identity) and
  `componentSourceTrustHash` (SHA-256, used for trust decisions).
- `embedReferencedComponents` (copies referenced library components into the model's
  `componentLibrary`), `compareEmbeddedComponents` (match / mismatch / missing vs local),
  `resolveUserComponentDescriptor`, `componentInstanceDefaults`, `localComponentToolId`
  (tool id `local:<key>`), `resolveBranchTool` (`stale-local` resets the armed tool).
- Branch "Local Component" (`userComponent`) appears in the Custom group of Component Type and in the chooser.
- Drift: a branch whose embedded copy differs from local shows `user-component-drift`
  with **update from local library** (`user-component-update-local`).
- Trust: see section 6.2 and 10.3.
- `ui:componentLibrary` (316 lines), `ui:componentAuthoring`, `ui:componentRegistry`.
- The companion server's test file is not under `src/ui/tests`.

### 12.3 Limits to keep (summary)
- 256 KiB per component file; 256 components; 4 MiB aggregate; 256 KiB request body;
  15 s body timeout; slug file names ≤64 chars; exclusive create (no overwrite);
  loopback-only creation by default.

---

## 13. Keyboard shortcuts (complete)

| Key | Scope | Behaviour | Source |
| --- | --- | --- | --- |
| Ctrl/Cmd+Z | Global, not in INPUT/TEXTAREA/SELECT/contentEditable | Undo | `shell/appBehavior.ts` |
| Ctrl/Cmd+Shift+Z | Global, same guard | Redo | same |
| Ctrl/Cmd+D | Global, same guard; only when duplication applied | Duplicate selection | same |
| Ctrl/Cmd+K | Global | Toggle command palette | `StudioShell.tsx` |
| Ctrl/Cmd+\ | Global | Show or hide project outline | `StudioShell.tsx` |
| Ctrl/Cmd+G | Canvas (not in fields); needs ≥2 eligible ungrouped members | Create subnetwork | `FlowCanvas.tsx` |
| Delete / Backspace | Canvas (not in fields) | Delete selection (prevents default) | `FlowCanvas.tsx` |
| Escape | Canvas | Cancel: chooser → member picker → pending source → armed tool; clears connect error | `FlowCanvas.tsx` |
| Escape | Dialogs and popovers | Close (model view, confirm, new model, repeat, split, component editor, formula browser, health popover, variant menu, palette) | each component |
| Enter | Dialogs | Accept (confirm, repeat, split) | each component |
| Tab | Dialogs | Trapped inside the dialog | each component |
| Ctrl/Cmd+Enter | Model Text | Apply | `TextModelView.tsx` |
| Ctrl/Cmd+Enter | Note editing | Commit note | `CanvasNote.tsx` |
| Escape | Note editing | Discard note edit | `CanvasNote.tsx` |
| Enter | Text fields (name, number, unit, property inputs) | Commit | each component |
| Escape | Number and unit fields | Revert | `NumberField`, `UnitInput` |
| Ctrl/Cmd+Space | Formula chip editor | Open suggestions | `FormulaExpressionEditor.tsx` |
| ArrowUp/ArrowDown, Enter/Tab, Escape | Formula suggestions | Move, accept, close | same |
| Backspace/Delete | Formula chip editor | Remove selected chip whole | same |
| Ctrl/Cmd+Z | Formula chip editor | Blocked natively (store undo applies after commit) | same |
| ArrowUp/ArrowDown, Enter, Escape | Command palette | Move, run, close | `CommandPalette.tsx` |
| ArrowLeft/ArrowRight, Home/End | Focused chart | Step or jump cursor | `InteractiveChart.tsx` |
| ArrowLeft/ArrowRight | Time scrubber | Step one sample | `FlowCanvas.tsx` |
| ArrowLeft/Right/Up/Down | Colour-legend sliders | Nudge 2% of span | `FlowCanvas.tsx` |
| Enter / Escape | Variant rename and new | Commit / cancel | `VariantPicker.tsx` |
| Enter / Escape | Plot rename | Commit / cancel | `ResultPlots.tsx` |
| Enter / Escape | Run name, rename, schedule paste fallback | Commit / cancel | `RunHistoryPanel.tsx`, `ScheduleEditor.tsx` |
| Enter / Space | Workspace tab | Activate | `shell/common.tsx` |
| Enter | Table header | Sort | `ModelTableView.tsx`, `ResultsPanel.tsx` |
| Ctrl/Cmd+Z | Any other text field | Applies to that field (manual §6.13) | native |
| Ctrl/Cmd+Y | — | Not bound | |

- Global shortcuts ignore events whose target is a text field, so typing is safe.
- Undo and redo are not bound to Ctrl+Y.
- `wsb#3` (tab traversal trapped in Text modal), `net#33` (Ctrl/Cmd+D), `net#29` (Ctrl/Cmd+G), `stu#4` (Ctrl/Cmd+K), `stu#2` (Ctrl+\).

---

## 14. Notable UX rules and invariants

- **Amber means selection only.** Nothing at rest may be amber (`canvasPalette.ts` rule 2).
  Base colours say which network an element belongs to (cyan fluid, copper thermal);
  magnitude is the colour-by ramp's job.
- **Glyph grammar**: internal circle, boundary rounded square, solid diamond (dashed
  when ambient), P&ID symbols for branches, dashed lines for conductors.
- **Status icons**: amber triangle (readiness, "Needs attention"); red circle
  (validation, "Error"); healthy rows show nothing; collapsed sections show the
  worst child icon.
- **Quiet empty model**: a fresh untitled model is not validated until something is
  authored (`rh#R4`).
- **Validation** is debounced 300 ms and re-runs on every config change. It also runs before each solve.
- **Stale results** are flagged by the health pill suffix, the results banner, the
  channel explorer marker and the property panel. Notes and reordering never mark
  results stale.
- **Layout rules**: no bottom drawer; contextual inspector (mounts on selection,
  gives width back otherwise); outline hideable with Ctrl+\; toolbar never overlaps
  at 760–1440 px, Run always reachable (`rh#R2`).
- **Atomic file loads**: a malformed or invalid `.fn` never replaces the open model.
  `loadFile` returns before any state change on errors.
- **Discards are permanent and confirmed**. Undo does not cover them.
- **Manual run locked during a sweep** (`[S]`): one solver client, one run at a time.
- **Run-to-model ownership**: a run completion never writes into a different
  document (token check), and is filed under the variant it started under.
- **Canvas refits only on configEpoch** (wholesale replacement or variant switch),
  never on incremental edits.
- **Reduced motion** is honoured (`prefers-reduced-motion` in `index.css`).
- **Focus** is restored when dialogs close. Dialogs trap Tab. Escape closes.
- **Live regions**: health pill (`role=status`, polite), canvas and subnetwork
  announcements, text-model announcements, formula-editor announcements, progress
  "Iter" text. Screen-reader labels exist for icon-only rail buttons.
- **Issues popover** is portaled above the canvas (z-index 100) and must not be occluded (`net#34`).
- **Error boundaries** per centre view and for the property panel: one failing view does not
  blank the app (`ui:errorBoundary`).
- **Session-only is deliberate**: sweeps, plots, colour-by and camera never enter the
  model, autosave or undo.
- **Notes and reorder** are presentation-only for staleness and provenance.
- **Unit display only**: units never change the stored SI model; inputs convert on commit.

---

## 15. Constants and limits (portable reference)

| Constant | Value | Where |
| --- | --- | --- |
| Undo/redo cap | 100 entries | `store.ts` `HISTORY_CAP` |
| Run history cap | 10 runs per variant (oldest dropped) | `runHistory.ts` `RUN_HISTORY_CAP` |
| Inspector width | default 300, min 240, max 560 px | `StudioShell.tsx` |
| Validation debounce | 300 ms | `appBehavior.ts` |
| Sig figs | 3, 4, 5, 6; default 4 | `ResultsPanel.tsx`, `utils.ts` |
| Repeat / split count | integer 2–200 (total instances or segments, original included) | `repeatSelection.ts` `REPEAT_COUNT_MIN/MAX` |
| Sweep variants | 1–25; default 5 | `sweep/types.ts`, `uiPolicy.ts` |
| Plot channels | max 40 per plot | `resultPlots.ts` `PLOT_CHANNEL_CAP` |
| Plot overlays | max 4 runs per plot | `PLOT_COMPARE_CAP` |
| Default channel selection | 8 | `channels.ts` `DEFAULT_CHANNEL_LIMIT` |
| Aggregate series cap | 40 | `channelViews.ts` |
| Flow paths | max 12 | `flowPath.ts` `MAX_FLOW_PATHS` |
| Chart ticks | max 100 | `chartMath.ts` `MAX_TICKS` |
| Diary events | max 200 | `convergenceDiary.ts` `DIARY_EVENT_CAP` |
| Diary message length | 240 chars | `DIARY_MESSAGE_CAP` |
| Diary collapsed | first 5 | `diaryPresentation.ts` `DIARY_COLLAPSED_COUNT` |
| Diary version | 1 | `DIARY_VERSION` |
| Diary stall sample threshold | 10 samples; improvement factor 0.5 | `convergenceDiary.ts` |
| Diary rebound factor | ×10 | `REBOUND_FACTOR` |
| Transient milestones | 25%, 50%, 75% | `TRANSIENT_MILESTONE_FRACTIONS` |
| Grid | 15 px | `canvasGeometry.ts` `CANVAS_GRID_SIZE` |
| Fluid node size | boundary 26, internal 22; solid 26 | `canvasGeometry.ts` |
| Group size | 140 × 80 | `GROUP_WIDTH/HEIGHT` |
| Note size | default 180 wide; min 90 × 60 | `NOTE_*` |
| Zoom tiers | full ≥0.6 (dense 0.75); names ≥0.45 (dense 0.6); sparse ≥0.3 | `zoomTiers.ts` |
| Dense element threshold | 50 | `DENSE_ELEMENT_COUNT` |
| Canvas zoom | minZoom 0.2; fitView padding 0.15, maxZoom 1.25 | `FlowCanvas.tsx` |
| Handle highlight | 5 → 7 px, gold outline | manual §6.4 |
| 3D depth opacity | near 1, far 0.55 | `projection3d.ts` |
| 3D orbit | ≈0.4 deg per px | `FlowCanvas.tsx` |
| Triad | 62 px | `Canvas3DControls.tsx` |
| Metres per pixel (default) | 0.05 | `physicalLayout.ts` |
| Legend nudge | 2% of span | `FlowCanvas.tsx` |
| Formula menu | width 300, max height 264 | `FormulaExpressionEditor.tsx` |
| Formula browser | `formulaBrowserWidth`, clamped to viewport | `formulaBrowserLayout.ts` |
| Hover card | width 260, gap 8, margin 8 | `HoverCard.tsx` |
| Default unit preset | SI | `units.ts` |
| Default solver | steady, tol 1e-6, maxIter 200, relaxation 0.9 | `store.ts` `defaultConfig` |
| Default fluid | incompressible, water | `store.ts` |
| Default network name | "Untitled network" | `store.ts` |
| Default new-model choice | Blank network | `NewModelDialog.tsx` |
| Companion port | 4174 (vite preview 4173) | `scripts/serve.ts` |
| Companion host | 127.0.0.1 | same |
| Component file max | 256 KiB; 256 files; 4 MiB total | same |
| Component body max | 256 KiB; read timeout 15 s | same |
| Component name | slug ≤64 chars | same |
| Run file format | `openflume.runs/1` | `runsFile.ts` |
| Diary and export file names | `<run>-diary-<hash8>.json|txt`; `<name>.fn`; `<name>.runs.json` | `diaryPresentation.ts`, `utils.ts`, `runsFile.ts` |
| Run name default | "Run N" (monotonic, survives deletions) | `store.ts` `runSeq` |
| Node defaults (palette) | P 101325 Pa, T 293 K, volume 0.1 m³ (internal) | `commandPalette` |

---

## 16. Observations for the port (gaps and inconsistencies to decide on)

1. **New does not confirm unsaved changes.** `NewModelDialog` accept calls
   `newNetwork` / `newNetworkFrom` directly, without reading `dirty`. Load and
   Example both confirm. Decide whether New should confirm.
2. **Load refuses a model with validation errors.** `Toolbar.loadFile` returns
   before loading when `validateNetwork` reports errors. The manual §6.2 says
   Load opens half-finished models and their issues show in the health pill.
   The two agree only if "validation errors" are structural. Confirm the intent.
3. **Discard is not undoable** and clears the browser mirror. Intentional per
   the manual. Keep the confirmation.
4. **Run cap is per variant**, not global (manual §6.12 does not say so). Keep
   the per-variant rule.
5. **Sweeps run through the shared worker** and lock manual Run. A port with a
   second solver thread could lift the lock; the current behaviour is a
   deliberate single-client rule.
6. **Cancel is a hard stop** (terminate and respawn). The Rust port needs a
   cancel the solver checks cooperatively, or a discardable thread. This is a
   numerical-loop constraint, not a UI choice.
7. **Autosave is synchronous and un-debounced** on every commit. Fine for
   localStorage; for native persistence decide on a write policy, keeping
   "every edit is saved".
8. **Clipboard and pasted schedules** rely on the browser clipboard. egui has
   clipboard access, but TSV paste needs a platform check.
9. **Hover and tooltip timing** (`useHoverAnchor`) and **HoverCard** placement
   are presentation details; match behaviour, not pixels.
10. **Example-link fragment** (`#example=`) has no native equivalent. Use a CLI or
    launch argument (`--example <slug>`) and keep the "replace over existing work?" prompt.
11. **Companion library** is web-only in spirit (it is a localhost HTTP API that
    writes `.component.js`). A native app can read the same directory directly.
    Trust rules (hash approval, bundled-example trust, the "Run blocked" message) must
    be kept either way.
13. **Load is undoable but not run-restoring.** `setConfig` pushes an undo entry and
    clears the session (runs, plots, group tabs). Undo after a load restores the old
    model with an empty run list. Decide whether load should be undoable at all.
12. **Results mirror in browser storage** has no native analogue. Decide whether
    the native app keeps a session cache or relies on the `.runs.json` sidecar only.

---

## 17. Test coverage index (where to look)

**Playwright specs (`e2e/`)** [user-visible behaviour, UI integration]:

- `analysis-redesign.spec.ts` (7): empty first plot, disclosures, title run switch,
  transient time axis and tooltip, presets, no model mutation by plot inspection,
  axes (station, position, element order), independent plot tabs, two-run comparison.
- `connection-orientation.spec.ts` (7): left-right exits, vertical thermal
  attachment, recompute on drag, group container geometry, reversed flow, directional symbols.
- `diary.spec.ts` (4): steady diary and exports, long adaptive run, cancel mid-run
  partial diary, sweep variant diary and promotion.
- `example-link.spec.ts` (3 + docs link): link opens example and clears fragment,
  unknown slug, over-existing-work prompt, docs link.
- `fluid-catalogue.spec.ts` (4): picker favorites and catalogue, search, no-transport
  flags, unknown saved fluid.
- `formula-chips.spec.ts` (9): chips, autocomplete, atomic delete, explode, plain
  text toggle, portal, Formula Options, typed formulas.
- `formula-correlation.spec.ts` (4): formula binding preview, convection model
  select, chooser-built conductor with formula, focus to Text modal.
- `network.spec.ts` (38): the broad suite. Load, run, edit, persistence, save/load,
  validation, settings, drag-connect, units, transient charts, subnetworks,
  heated pipe, conjugate HT, model rail, chilldown, progress, cancel, adaptive,
  colour, scrubber, examples, global map, custom components, Ctrl+G, Model Table,
  run history, schedules, Ctrl+D, issues popover, fit-on-load, Model Text.
- `pid-canvas.spec.ts` (3): straight runs and valve glyph, compact glyphs and
  handles, result chips.
- `release-hardening.spec.ts` (R1–R4): transient edit-rerun robustness, toolbar
  layout at 760–1440 px, complex layout distribution, quiet empty model.
- `repeat.spec.ts` (8): repeat, undo, disabled reasons, split, round-trip,
  uncloned warnings, split eligibility, boundary-selection reason.
- `settings-tabs.spec.ts` (6): section navigation and reset, physics flags, default
  omission, advanced numerics, species transport, quasi-1-D solve from UI.
- `studio-shell.spec.ts` (9): outline and entity selection, filter and panel toggle,
  contextual inspector, command palette, variants scope, run clearing on load,
  discard, save with sidecar, new-model dialog.
- `sweep.spec.ts` (3): steady sweep end to end, invalid definition blocked, transient
  sweep locks manual Run and cancel keeps rows.
- `workspace-sidebars.spec.ts` (3): canvas tools Diagram-only, group tab keeps tools,
  Text modal traps Tab.

**Unit tests (`src/ui/tests/`)**: one per logic module (examples: `channels`,
`channelContext`, `channelViews`, `colorData`, `convergenceDiary`,
`diaryPresentation`, `runHistory`, `runsFile`, `units`, `format`, `formulaCompletion`,
`formulaBrowserLayout`, `provenance`, `plotSeries`, `resultPlots`, `chartMath`,
`entitySummary`, `repeatSelection`/`repeat`/`repeatStore`/`repeatGuardParity`,
`zoomTiers`, `labelLayout`, `flowPath`, `physicalLayout`, `projection3d`,
`scheduleParse`, `textModelSync`, `modelText`, `csv`, `exampleLink`,
`problemTemplates`, `runDiarySession`, `runPreflight`, `runController`,
`selectionInspect`, `selectionFromError`, `solidPropertyUi`, `convectionModel`,
`settingsJson`, `sweepTargets`, `sweepVariants`, `sweepStore`, `sweepSummary`,
`sweepUi`, `componentLibrary`, `componentAuthoring`, `componentRegistry`,
`workerClient`, `workerProtocol`, `solverWorker`, `storeActions`, `groups`,
`connectionRules`, `connectionGeometry`, `canvasGeometry`, `canvasLayout`,
`canvasVisibility`, `canvasDnd`, `workspaceLayout`, `resultFindings`,
`namedFluidsUi`, `advancedComponents`, `leeMartin`, `reactingJunction`,
`pidSymbols`, `flowPath`, `utils`, `diaryPresentation`).
Component tests: `analysisShell`, `channelExplorerComponent`,
`convergenceDiarySection`, `convectionModel`, `errorBoundary`,
`formulaExpressionEditor`, `formulaUnitInput`, `junctionUi`, `kTablePanel`,
`multiPropertyPanel`, `namedFluidsUi`, `propertyPanelGaps`, `repeatDialog`,
`settingsFluidPicker`, `settingsPhysics`, `settingsTabs`, `shellComponents`,
`solidPropertyField`, `solidPropertyModes`, `speciesEditor`, `splitPipeDialog`,
`moduleSmoke`.
Model-level example tests (not UI): `examples`, `sanity-examples`, `gfssp-benchmarks`,
`nureth`, `chilldown*`, `cavitatingVenturi`, `lh2StorageTank`, `leeMartin`.
