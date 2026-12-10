# Local Image Generation

Image models that run on this computer, free and private, through
[MFLUX](https://github.com/mflux-community/mflux) (MLX on Apple silicon). Apart
from [Local Models](local-models.md): neither needs Ollama nor the other.

## Setup

The **Local Image Generation** card in Providers does it all:

1. **Install the image engine.** MFLUX goes into a Python environment inside
   ThingMaker's data folder (`local-models/images/engine`), about 1 GB. If the
   Mac has no [uv](https://docs.astral.sh/uv/), Astral's official installer puts
   one in ThingMaker's folder too. Nothing else on the Mac changes.
2. **Download a model.** The list is part of ThingMaker, never fetched, and
   rated against this computer's memory. Each entry is a pre-quantized 4-bit
   build at a fixed revision:

   | Model | Size | Good for | License |
   |---|---|---|---|
   | FLUX.2 [klein] 4B | 4.6 GB | All-round pictures, edits from reference pictures. The quickest. | Apache 2.0 |
   | Z-Image Turbo | 5.9 GB | Photorealistic pictures and text inside pictures. | Apache 2.0 |
   | FLUX.2 [klein] 9B | 9.5 GB | More detail, edits. Slower; 24 GB of memory or more. | FLUX Non-Commercial |
   | Qwen-Image 2.1 | 9.6 GB | Detailed, photorealistic pictures. Slow (40 steps). | Apache 2.0 |
   | Ideogram 4.6 | 9.7 GB | Posters, logos and signs: the best at text inside pictures. Slow. | Ideogram 4.6 Non-Commercial |

   Ideogram 4.6 is an unofficial 4-bit conversion
   (`Ouinche/Ideogram-4.6-dev-MLX-4bit`); only its `image-model` folder is
   downloaded, not the 5.8 GB prompt writer beside it. MFLUX's release cannot run
   it yet, so ThingMaker carries the code that can (see
   [Engine patches](#engine-patches)).

3. **Try it.** Makes a 512 × 512 test picture on the card.

On a 16 GB M4, FLUX.2 [klein] 4B makes a 768 × 768 picture in about 45 seconds.
Other computers (Windows, Intel Macs) show the card with the reason it cannot run.

## The Local Artist

In any team, **Add a helper → Local Artist** adds a helper on an installed
image model (`@image/<id>`) with the `image` capability, so the lead hands it
picture work instead of a cloud artist. It is an image model, not an agent:

- Each task is one picture description. The helper gets the task alone — no
  worker preamble, project brief or team chat — plus its standing instructions
  as a house style, and the task's picture files as references.
- Optional lines in the task: `Size: 1024x768` (one number for a square,
  256–1536, rounded to 16; default 1024), `Save as: art/hero.png` (inside the
  workspace), `Count: 2` (up to 4), `Seed: 42`, `Reference: path.png`
  (FLUX.2 [klein] only).
- Pictures go to `output/imagegen/` unless the task names a file. The reply is
  the picture as Markdown (shown inline) and its path, size, seed and time.

A session can also be opened straight on an image model (the model menu's
**Image** group): each message is a picture, and pictures attached to a message
are references. Each picture in its replies has a pencil: it attaches that
picture to the next message, so the message edits it ("make it flat 2D"). On a
model that only makes new pictures (Z-Image Turbo) the pencil is disabled and
says to switch to FLUX.2 [klein].

Beside the pencil, a brush opens the picture to paint the part to change.
"Use the painted area" attaches the original and the painted copy, in that
order. The image agent reads such a pair (same size, a small or middling
share changed) as a painted edit: MFLUX has no mask for FLUX.2 [klein], so
the model gets the painted copy with "change only the pink area", and its
result is pasted back into the original inside the painted area only (the
mask grown and feathered), in the engine's own Python and Pillow. The rest
of the picture stays exactly as it was, at its own size.

## In any session: the Local images connection

Once image generation is set up (the engine and at least one model), every
Claude Code and Codex session, and every helper on them, gets the built-in
**Local images** connection: an MCP server with one tool, `generate_image`
(`prompt`, plus optional `width`, `height`, `count`, `seed`, `save_as`,
`references` and `model`). So any agent can make a picture itself, with no
Local Artist in its team. The tool saves PNGs in the session's workspace and
returns their paths and a Markdown line that shows the picture.

- **On by default** for a session or helper that inherits its provider's setup.
- **Per session:** under **Skills and connections** (on the new-session screen
  for Claude Code and Codex, and for each lead and helper in a team), choose
  **Custom selection**: Local images starts ticked there; untick it to leave
  it out. A saved selection is kept when the session is resumed.
- **Local agents** (Claude Code or Codex on Ollama) get it only when ticked:
  their own model already fills this computer's memory.
- **Gemini** gets it on its native ACP transport (a session that leads a
  team); the stream-json bridge cannot carry a session's servers.
- Not offered to local chats or image-model sessions, nor where pictures
  cannot be made (Windows, Intel Macs). A selection that names it still
  starts when image generation is not set up, just without it.

### Cloud first, local on request

Local pictures are free but slower and plainer than a cloud image model, so
where one is at hand it comes first, and local pictures are made when the
person asks for them (local, offline, private, free) or nothing else can:

- **Codex** is told its own image generation (GPT's) comes first; it falls
  back to local-images when that is unavailable or its limit is spent.
- **A session that leads a team** is told to check `list_workers` and hand a
  picture to a Codex (GPT) worker with capability `image`.
- **A helper** with no image tool of its own uses local-images as before.
- **The team router** sends an `image` task to a Codex worker first, then
  another agent, and a Local Artist last, whatever their quota pressure. A
  Local Artist named in `delegate` still takes the task.

The server is ThingMaker's own executable (`--thingmaker-local-images-mcp`),
started by the agent over stdio for that session's workspace. Generation is
the same as the Local Artist's: offline, sandboxed, one picture at a time.

## Progress

MFLUX prints each denoising step on stderr (` 44%|████▍ | 4/9 [00:20<00:25]`).
ThingMaker reads those lines into stages: waiting for the computer, loading
the model (no share yet, so the bar moves on its own), each step with
MFLUX's estimate of the time left, saving, then done.

- In an image session or a Local Artist's job, each request is a tool call
  whose `_meta["thingmaker/imageProgress"]` carries the stage, step counts,
  pictures and time; the transcript draws it as a progress card, which ends
  as a one-line "Picture made in 42 s" above the picture.
- **Try it** on the Providers card streams the same progress.
- The Local images connection sends MCP progress notifications (hundredths
  of the request, with the stage in words) when the client asks for them;
  whether a bar shows depends on the agent's app.

On a 16 GB M4, Z-Image Turbo at 512 × 512 loads in about 8 s and takes
nine steps of about 4 s.

## How it runs

- The session or helper runs ThingMaker's own small ACP agent
  (`--thingmaker-local-image`): the [local chat agent](local-models.md)'s
  protocol with an image backend in place of Ollama. Conversations are kept
  with local chats, so they resume.
- MFLUX runs offline (`HF_HUB_OFFLINE`) inside the same macOS sandbox as a
  local agent, which reaches this computer and nothing else.
- One picture is made at a time on the computer (a lock file), and image jobs
  share the one-local-job-at-a-time gate with local models.
- On a computer with 16 GB of memory or less, every model runs in MFLUX's
  low-memory mode (`--low-ram`). Qwen-Image 2.1 also reuses part of a step's
  work on steps that change little (`--step-cache-ratio 0.3`), which makes it
  about a quarter faster.
- Downloads use the engine's own Hugging Face client into ThingMaker's folder;
  a stopped download resumes. Deleting a model removes its files with the
  client's cache tool.

## Engine patches

Some models need code the MFLUX release does not have yet. ThingMaker carries
that code in `crates/thingmaker-supervisor/src/agents/local/image_patches/`,
builds it into its executable, and writes it to
`local-models/images/engine/thingmaker-patches/` before such a model makes a
picture (and when the engine is installed). A newer ThingMaker replaces the
copy whole. The files MFLUX installed are never changed.

Ideogram 4.6 is the one patch today. `ideogram46_generate.py` takes the same
options as MFLUX's commands, and maps the Ideogram code from DiffusionBear's
MFLUX fork (MIT) over the installed MFLUX for its own process only. With
`--low-ram` it releases the text encoder once the prompt is read. The patch
folder's README says where each file comes from and what ThingMaker changed.

## Code

- `crates/thingmaker-supervisor/src/agents/local/images.rs`: the model list,
  installing, downloading, request parsing, generating and the agent backend.
- `crates/thingmaker-supervisor/src/agents/local/image_patches.rs` and
  `image_patches/`: the engine patches.
- `crates/thingmaker-supervisor/src/agents/local/images_mcp.rs`: the Local
  images connection's MCP server.
- `apps/desktop/src-tauri/src/commands/local_images.rs`: the card's commands,
  and which sessions get the connection (`prepare`).
- `apps/desktop/src/components/LocalImagesCard.tsx`: the card.

## Tests

- `agents::local::images::tests`: requests, paths, sizes, the reply, installed
  state and process handling.
- `agents::local::images_mcp::tests`: the tool, its arguments and errors;
  `a_real_call` makes a real picture with `THINGMAKER_REAL_IMAGES`.
- `commands::local_images::tests`: which sessions get the connection;
  `a_claude_session_makes_a_picture_with_local_images` (ignored) has a real
  Claude Code session use it.
- `agents::local::images::tests::a_real_picture`: with
  `THINGMAKER_REAL_IMAGES=<ThingMaker data>/local-models/images`, installs what
  is missing (network) and makes a real picture, with FLUX.2 [klein] 4B or the
  model `THINGMAKER_REAL_IMAGE_MODEL` names (`ideogram-4.6`, say).
- `agents::local::image_patches::tests`: the built-in list matches the patch
  folder, and an installed copy is kept or replaced whole.
