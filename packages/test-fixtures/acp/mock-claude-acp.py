#!/usr/bin/env python3
"""A mock of `claude-agent-acp` 0.89.1 (first captured from 0.76.0, then 0.84.0), to the shape the real adapter answers.

Written from a capture of the real one rather than from its README. What
the desktop depends on:

- it negotiates ACP protocol version **1**, and names itself in `agentInfo`
  with its capabilities under `agentCapabilities`;
- the **client chooses nothing about the session id**: `session/new` answers
  with a UUID of the agent's own, and `session/load` takes that id back;
- model and permission mode are **config options**, set after the session
  exists, not launch flags;
- `session/prompt` answers only when the turn is over, with its stopReason;
- message chunks carry **no `messageId`**;
- `usage_update` carries the account's rate limit as `_meta["_claude/rateLimit"]`;
- a running turn is steered with `_session/steering`.

It writes `session/new`'s `_meta` to stderr as `meta: <json>`, so a test can
see what the desktop asked the SDK for.

Flags:
  --limit          every prompt is refused with the real rate-limit error
  --chat-incomplete-limit  break output framing before a typed rate-limit reply
  --chat-unknown-limit     report spent quota, then exit without answering the prompt
  --tool-then-limit  report a tool call before the rate-limit error
  --ask            the first prompt asks for permission before it does anything
  --session=<id>   the id `session/new` hands out (default: a fixed UUID)
  --refuse-model=<id>  a listed model the account cannot select
  --hang           a prompt is never answered and nothing is sent: a dead turn
  --hang-in-tool   a prompt starts a tool call and then waits in it, the way
                   an orchestrator waits in `await_jobs`; `session/cancel`
                   ends it
  --slow=<s>       a prompt waits this many seconds before its turn runs, so a
                   test can act while it is running
  --refuse-first   the first prompt's turn ends in a refusal
  --echo           each turn starts by saying `got: <prompt text>`
  --no-steer       steering is not advertised
  --echo-steer     a steer is echoed back as a user message, as some agents do
  --legacy-ids     answers as 0.84.0 did, listing Fable as `claude-fable-5-1`
                   (0.89 calls it `fable`)
  --review         plays an Ultra-Review reviewer: Reviewer A reports one
                   finding, the others none; every cross-examination confirms,
                   every rebuttal defends, and the Chair confirms everything
  --follow-plan    plays a Big Thing orchestrator: answers a planning prompt
                   with a plan block, a briefing with an acknowledgement, and a
                   continuation by writing a file, running the milestone's
                   check as a shell call and reporting that milestone done
"""
import json
import sys
import threading
import time

write_lock = threading.Lock()
LIMIT = "--limit" in sys.argv
TOOL_THEN_LIMIT = "--tool-then-limit" in sys.argv
HANG = "--hang" in sys.argv
HANG_IN_TOOL = "--hang-in-tool" in sys.argv
hanging = {}
ASK = "--ask" in sys.argv
FOLLOW = "--follow-plan" in sys.argv
REVIEW = "--review" in sys.argv
REFUSE_FIRST = "--refuse-first" in sys.argv
ECHO = "--echo" in sys.argv
NO_STEER = "--no-steer" in sys.argv
ECHO_STEER = "--echo-steer" in sys.argv
LEGACY = "--legacy-ids" in sys.argv
NO_FORK = "--no-fork" in sys.argv
FABLE = "claude-fable-5-1" if LEGACY else "fable"
prompts = {"count": 0}
cwds = {}
turns = {"count": 0}


def option(name, default):
    prefix = name + "="
    return next((arg[len(prefix):] for arg in sys.argv if arg.startswith(prefix)), default)


SESSION = option("--session", "d847b2a3-c7b5-4459-8b0f-02fdd03031a4")
# The id `session/fork` hands out for a copy of SESSION.
FORK = "e958c3b4-d8c6-4560-9c13-13ee14142b5b"
# The id of a copy that ends at a message (the AIR fork point).
FORK_AT = "a7c2f1d0-5b3e-4c8a-9f61-2d4e8b0c7a19"
# A model this account cannot select, the way an exhausted Fable behaves.
REFUSE_MODEL = option("--refuse-model", None)
SLOW = float(option("--slow", "0"))
# A turn that leaves a Bash command running in the background, whose output
# goes to this file — as Claude Code reports it to a client that is not AIR.
BACKGROUND = option("--background", None)
NATIVE_BACKGROUND = option("--native-background", None)
mode = "default"
model = "opus"
effort = "default"
next_request_id = 1000


def send(message):
    with write_lock:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()


def update(session_id, payload):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session_id, "update": payload}})


def config_options():
    global mode, model, effort
    return [
        {
            "id": "mode",
            "name": "Mode",
            "category": "mode",
            "type": "select",
            "currentValue": mode,
            "options": [
                {"value": "default", "name": "Manual"},
                {"value": "acceptEdits", "name": "Accept edits"},
                {"value": "plan", "name": "Plan"},
                {"value": "auto", "name": "Auto"},
                {"value": "bypassPermissions", "name": "Bypass permissions"},
            ],
        },
        {
            "id": "effort",
            "name": "Effort",
            "category": "thought_level",
            "type": "select",
            "currentValue": effort,
            "options": [{"value": level, "name": level.title()} for level in ["default", "low", "medium", "high", "xhigh", "max"]],
        },
        {
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": model,
            "options": [
                {"value": "default", "name": "Default (recommended)", "description": "Opus 5.5"},
                {"value": "opus", "name": "Opus 5.5", "description": "Best for everyday, complex tasks"},
                {"value": FABLE, "name": "Fable 5.1", "description": "Most capable for your hardest and longest-running tasks"},
                {"value": "sonnet", "name": "Sonnet 5.5", "description": "Efficient for routine tasks"},
                {"value": "haiku", "name": "Haiku 4.5", "description": "Fastest for quick answers"},
                {"value": "claude-sonnet-5", "name": "Sonnet 5", "description": "Efficient for routine tasks"},
            ],
        },
    ]


def initialize():
    return {
        "protocolVersion": 1,
        "agentCapabilities": {
            "promptCapabilities": {"image": True, "embeddedContext": True},
            "mcpCapabilities": {"http": True, "sse": True},
            "loadSession": True,
            "sessionCapabilities": {"close": {}, "delete": {}, "list": {}, "resume": {}, "subagents": {}, **({} if NO_FORK else {"fork": {}})},
        },
        "agentInfo": {"name": "@agentclientprotocol/claude-agent-acp", "title": "Claude Agent", "version": "0.84.0" if LEGACY else "0.89.1"},
        "authMethods": [],
        "_meta": {"steering": {"supported": not NO_STEER}},
    }


def run_turn(session_id):
    """One turn that delegates to a subagent, as a `Task` tool call.

    No `state_update` is sent, because the real adapter has none: its whole
    turn-completion signal is the `session/prompt` response's `stopReason`.
    """
    global next_request_id
    update(session_id, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Looking "}})
    update(session_id, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "at it."}})
    if ASK:
        # The adapter asks the client, and names its own option ids; the kind
        # is the part ACP defines and the part the desktop matches on.
        request_id = next_request_id
        next_request_id += 1
        send({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": "session/request_permission",
            "params": {
                "sessionId": session_id,
                "title": "Run `pnpm test`",
                "options": [
                    {"optionId": "allow_once_1", "name": "Yes", "kind": "allow_once"},
                    {"optionId": "allow_always_1", "name": "Yes, and don't ask again", "kind": "allow_always"},
                    {"optionId": "reject_once_1", "name": "No", "kind": "reject_once"},
                ],
            },
        })
    update(session_id, {
        "sessionUpdate": "tool_call",
        "toolCallId": "toolu_01",
        "title": "7.3-pricing",
        "kind": "think",
        "status": "in_progress",
        "name": "Task",
        "rawInput": {"description": "7.3-pricing", "subagent_type": "general-purpose", "prompt": "work the task"},
    })
    update(session_id, {"sessionUpdate": "tool_call_update", "toolCallId": "toolu_01", "status": "completed"})
    update(session_id, {
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "BIGTHING-REPORT: milestone=1 status=complete note=done"},
    })
    update(session_id, {
        "sessionUpdate": "usage_update",
        "used": 1200,
        "size": 200000,
        "_meta": {"_claude/rateLimit": {"status": "allowed_warning", "resetsAt": 1790800000, "rateLimitType": "five_hour", "utilization": 0.82}},
    })


def review_reply(text):
    """An Ultra-Review turn's JSON block, by the phase the prompt names."""
    import re
    asked = sorted(set(re.findall(r"### (F\d+) ·", text)), key=lambda f: int(f[1:]))
    if "You are also the Chair" in text:
        items = [{"finding": f, "outcome": "confirmed", "severity": "medium", "summary": "It holds up.", "fix": "Fix it."} for f in asked]
        block = {"verdict": {"recommendation": "approve_with_fixes" if items else "approve", "headline": "Reviewed by the mock panel", "summary": "Done.", "findings": items}}
    elif "Rebuttal, round" in text:
        block = {"rebuttals": [{"finding": f, "action": "defend", "argument": "It stands."} for f in asked]}
    elif "Cross-examination, round" in text:
        block = {"replies": [{"finding": f, "stance": "confirm", "argument": "Checked it.", "evidence": "a.txt:1"} for f in asked]}
    elif "You are Reviewer A" in text:
        block = {"findings": [{"title": "a.txt says two", "severity": "low", "file": "a.txt", "line": 1, "claim": "It should say one.", "evidence": "a.txt:1"}]}
    else:
        block = {"findings": []}
    return "Reviewed.\n```json\n" + json.dumps(block) + "\n```"


def prompt_text(params):
    return "\n".join(block.get("text", "") for block in (params.get("prompt") or []) if isinstance(block, dict))


def say(session_id, text):
    update(session_id, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})


def follow_turn(session_id, text):
    """One turn of a model that does what Big Thing asks, to the protocol."""
    import os
    import re
    turns["count"] += 1
    if "setting up a Big Thing goal" in text:
        say(session_id, "Here is the plan.\n\nBIGTHING-PLAN\nmilestone: Write the first file\ncheck: command true\nstep: write it\nmilestone: Write the second file\ncheck: command true\nstep: write it\nEND-BIGTHING-PLAN")
        return
    if "You are working under Big Thing" in text:
        say(session_id, "Understood. I will work the milestones in order.")
        return
    found = re.search(r"Milestone (\d+)/(\d+)", text)
    if not found:
        say(session_id, "Nothing to do.")
        return
    number = found.group(1)
    root = cwds.get(session_id)
    if root:
        with open(os.path.join(root, f"work-{number}-{turns['count']}.txt"), "w") as handle:
            handle.write(f"milestone {number}\n")
    check = re.search(r"Its check: `([^`]+)` must exit 0", text)
    if check:
        call = f"toolu_check_{turns['count']}"
        update(session_id, {"sessionUpdate": "tool_call", "toolCallId": call, "title": check.group(1), "kind": "execute", "status": "in_progress", "rawInput": {"command": check.group(1)}})
        update(session_id, {"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed", "rawOutput": "ok"})
    say(session_id, f"Milestone {number} is done.\nBIGTHING-REPORT: milestone={number} status=complete note=wrote the file")


for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        message = json.loads(line)
    except json.JSONDecodeError:
        continue
    method = message.get("method")
    request = message.get("id")
    params = message.get("params") or {}

    if method is None:
        # A response to something we asked (a permission request). The mock
        # does not act on it; the test reads the desktop's decision from the
        # event stream instead.
        continue
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": request, "result": initialize()})
    elif method == "session/new":
        sys.stderr.write("meta: " + json.dumps(params.get("_meta")) + "\n")
        sys.stderr.flush()
        cwds[SESSION] = params.get("cwd")
        send({"jsonrpc": "2.0", "id": request, "result": {"sessionId": SESSION, "configOptions": config_options()}})
    elif method == "session/fork":
        # A copy of the session under a new id of the agent's own. Like a
        # resume it does not replay the conversation it copied.
        source = params.get("sessionId")
        if source != SESSION:
            send({"jsonrpc": "2.0", "id": request, "error": {"code": -32602, "message": f"no session {source}"}})
        else:
            sys.stderr.write("fork: " + json.dumps(params) + "\n")
            sys.stderr.flush()
            point = (((params.get("_meta") or {}).get("jetbrains") or {}).get("air") or {}).get("fork") or {}
            if point and point.get("messageId") != "m-reply-1":
                send({"jsonrpc": "2.0", "id": request, "error": {"code": -32602, "message": f"Fork point message {point.get('messageId')} was not found"}})
            else:
                copy = FORK_AT if point else FORK
                cwds[copy] = params.get("cwd")
                send({"jsonrpc": "2.0", "id": request, "result": {"sessionId": copy, "configOptions": config_options()}})
    elif method == "session/load":
        loaded = params.get("sessionId")
        if loaded != SESSION:
            send({"jsonrpc": "2.0", "id": request, "error": {"code": -32602, "message": f"no session {loaded}"}})
        else:
            cwds[loaded] = params.get("cwd")
            # A load replays the session as updates before it answers.
            update(loaded, {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "earlier ask"}})
            update(loaded, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "earlier work"}})
            send({"jsonrpc": "2.0", "id": request, "result": {"sessionId": loaded, "configOptions": config_options()}})
    elif method == "session/set_config_option":
        # `configId` and a plain string `value`, as the real adapter reads
        # them; it ignores the `type` discriminator the desktop also sends.
        option_id = params.get("configId")
        value = params.get("value")
        if option_id == "mode":
            mode = value
        elif option_id == "effort":
            effort = value
        elif option_id == "model":
            # A model whose own allowance is gone is still *listed*; it just
            # cannot be selected. The adapter answers the call and leaves the
            # option where it was, which is why the desktop checks the value
            # that comes back rather than trusting the reply.
            if value != REFUSE_MODEL:
                model = value
        send({"jsonrpc": "2.0", "id": request, "result": {"configOptions": config_options()}})
    elif method == "session/prompt":
        # The real adapter answers this only when the turn is over, with its
        # stopReason and usage totals — so the turn's updates come first and
        # the response last. A client that expects an acknowledgement here
        # waits for the whole turn.
        if "--chat-unknown-limit" in sys.argv:
            update(params.get("sessionId"), {
                "sessionUpdate": "usage_update", "used": 0, "size": 0,
                "_meta": {"_claude/rateLimit": {"status": "rejected", "rateLimitType": "five_hour"}},
            })
            sys.exit(4)
        elif HANG:
            hanging["request"] = request
        elif HANG_IN_TOOL:
            update(params.get("sessionId"), {"sessionUpdate": "tool_call", "toolCallId": "toolu_wait", "title": "await_jobs", "kind": "other", "status": "in_progress"})
            hanging["request"] = request
        elif LIMIT or TOOL_THEN_LIMIT or "--chat-incomplete-limit" in sys.argv:
            if "--chat-incomplete-limit" in sys.argv:
                sys.stdout.write("invalid ACP line\n")
                sys.stdout.flush()
            if TOOL_THEN_LIMIT:
                update(params.get("sessionId"), {"sessionUpdate": "tool_call", "toolCallId": "before-limit", "title": "Already ran", "kind": "other", "status": "completed"})
            send({
                "jsonrpc": "2.0",
                "id": request,
                "error": {
                    "code": -32603,
                    "message": "Internal error: You've hit your session limit · resets 12:20am (Europe/Madrid)",
                    "data": {"errorKind": "rate_limit"},
                },
            })
        elif REVIEW:
            say(params.get("sessionId"), review_reply(prompt_text(params)))
            send({"jsonrpc": "2.0", "id": request, "result": {"stopReason": "end_turn"}})
        elif FOLLOW:
            follow_turn(params.get("sessionId"), prompt_text(params))
            send({"jsonrpc": "2.0", "id": request, "result": {"stopReason": "end_turn"}})
        elif NATIVE_BACKGROUND:
            session_id = params.get("sessionId")
            update(session_id, {"sessionUpdate": "async_task_spawned", "asyncTaskId": "native1", "toolCallId": "bash1", "description": "Windows build", "canStop": True, "outputFilePath": "C:/Temp/claude/tasks/native1.output"})
            if NATIVE_BACKGROUND == "complete":
                update(session_id, {"sessionUpdate": "async_task_state_update", "asyncTaskId": "native1", "state": "completed"})
            if NATIVE_BACKGROUND == "busy":
                hanging["request"] = request
            else:
                send({"jsonrpc": "2.0", "id": request, "result": {"stopReason": "end_turn"}})
        elif BACKGROUND:
            session_id = params.get("sessionId")
            call = "toolu_bg1"
            update(session_id, {"sessionUpdate": "tool_call", "toolCallId": call, "title": "Terminal", "kind": "execute", "status": "pending", "rawInput": {}, "_meta": {"claudeCode": {"toolName": "Bash"}}})
            update(session_id, {"sessionUpdate": "tool_call_update", "toolCallId": call, "title": "pnpm app", "rawInput": {"command": "pnpm app", "description": "Build and install the app", "run_in_background": True}})
            update(session_id, {"sessionUpdate": "tool_call_update", "toolCallId": call, "_meta": {"claudeCode": {"toolResponse": {"stdout": "", "stderr": "", "interrupted": False, "backgroundTaskId": "bmock1"}, "toolName": "Bash"}}})
            text = f"Command running in background with ID: bmock1. Output is being written to: {BACKGROUND}. You will be notified when it completes."
            update(session_id, {"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed", "rawOutput": text, "content": [{"type": "content", "content": {"type": "text", "text": "```console\n" + text + "\n```"}}]})
            say(session_id, "Started it in the background.")
            send({"jsonrpc": "2.0", "id": request, "result": {"stopReason": "end_turn"}})
        else:
            prompts["count"] += 1
            if SLOW:
                time.sleep(SLOW)
            if ECHO:
                say(params.get("sessionId"), "got: " + prompt_text(params))
            run_turn(params.get("sessionId"))
            stop = "refusal" if REFUSE_FIRST and prompts["count"] == 1 else "end_turn"
            send({"jsonrpc": "2.0", "id": request, "result": {"stopReason": stop}})
    elif method == "_session/steering":
        prompt = params.get("prompt") or []
        if not prompt:
            send({"jsonrpc": "2.0", "id": request, "error": {"code": -32602, "message": "steer params require a non-empty prompt array"}})
        else:
            send({"jsonrpc": "2.0", "id": request, "result": {}})
            if ECHO_STEER:
                update(params.get("sessionId"), {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": prompt_text(params)}})
    elif method == "_session/async_task/stop":
        assert params.get("sessionId") == SESSION
        assert params.get("asyncTaskId") == "native1"
        if NATIVE_BACKGROUND == "refuse":
            send({"jsonrpc": "2.0", "id": request, "result": {"stopped": False}})
        else:
            update(SESSION, {"sessionUpdate": "async_task_state_update", "asyncTaskId": "native1", "state": "stopped"})
            send({"jsonrpc": "2.0", "id": request, "result": {"stopped": True}})
    elif method == "session/cancel":
        sys.stderr.write("cancel received\n")
        sys.stderr.flush()
        if "request" in hanging:
            send({"jsonrpc": "2.0", "id": hanging.pop("request"), "result": {"stopReason": "cancelled"}})
    elif method == "session/close":
        send({"jsonrpc": "2.0", "id": request, "result": {}})
    elif request is not None:
        send({"jsonrpc": "2.0", "id": request, "error": {"code": -32601, "message": f"no method {method}"}})
