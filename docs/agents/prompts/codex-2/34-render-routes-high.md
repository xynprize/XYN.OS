Effort: high (block O, prompts 33 to 36)

# 34: model to RenderPlan, and render routes

Branch: `codex/c2-render-routes`, from 33's branch.

Codex 1's `xyn-render` takes a `RenderPlan`; the model has never been mapped to it (deferred until both merged; they now have). Read `contracts/` for `xyn-render` first.

- A pure adapter `fn render_plan(project: &Project, request: &RenderRequest) -> Result<RenderPlan, Error>` in `xyn-control`: audio clips, sampler tracks, gain, mute, sends and buses as far as `RenderPlan` supports them. Anything the plan can't express returns a typed error naming the track and the feature, never a silent drop.
- Routes `render.export` (mix, loop region or whole song, tail until silent) and `render.stems`, run on a worker thread off the control thread, with progress and completion as events and a cancel route. Output goes through Codex 1's all-or-nothing publication.
- Plug-in inserts are not renderable offline yet: refuse with a clear error listing them, unless the request says `bypassPlugins: true`.

Done when: fixture projects render byte-identically twice; a project with an unsupported feature names it; cancel leaves no published file; the control thread answers other requests while a render runs.
