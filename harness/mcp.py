#!/usr/bin/env python3
"""Uses `lc mcp` as an agent would. Needs the private world and a release build of `lc`.

    harness/mcp.py [SCREENSHOT.png]
"""
import base64, json, pathlib, subprocess, sys, threading, time

root = pathlib.Path(__file__).resolve().parent.parent
server = subprocess.Popen([root / "target/release/lc", "--cache", root / ".harness/cache", "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
watchdog = threading.Timer(90, server.kill)
watchdog.daemon = True
watchdog.start()
count = 0
early = {}


def request(method, **params):
    global count
    count += 1
    server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": count, "method": method, "params": params}) + "\n")
    server.stdin.flush()
    return count


def response(number):
    while number not in early:
        line = server.stdout.readline()
        if not line:
            sys.exit("the server ended")
        message = json.loads(line)
        early[message["id"]] = message
    return early.pop(number)


def call(tool, **arguments):
    return request("tools/call", name=tool, arguments=arguments)


def result(number):
    r = response(number)["result"]
    return r["isError"], r["content"][0].get("text", r["content"][0])


def check(what, ok, more=None):
    print("ok     " if ok else "FAILED ", what, "" if ok else more, flush=True)
    if not ok:
        server.stdin.close()
        server.wait()
        sys.exit(1)


hello = response(request("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "check", "version": "0"}))
check("initialize", hello["result"]["serverInfo"]["name"] == "lostcity", hello)
server.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
names = [t["name"] for t in response(request("tools/list"))["result"]["tools"]]
check("tools", "run_lua" in names and "screenshot" in names, names)
check("unknown method", response(request("nonsense"))["error"]["code"] == -32601)
check("guide", "bot.walkTo" in result(call("scripting_guide"))[1])

a, b = (f"m{int(time.time()) % 100000}{x}" for x in "ab")
logins = [call("start_bot", bot=name) for name in (a, b)]
check("two bots log in", all(not result(n)[0] for n in logins))
check("no second one of the same name", result(call("start_bot", bot=a))[0])
starts = [call("run_lua", bot=name, code="bot.skipTutorial().success") for name in (a, b)]
answers = [result(n) for n in starts]
check("leave the tutorial at once", answers == [(False, "true")] * 2, answers)

wrong = result(call("run_lua", bot=a, code="local x\nx.y = 1"))
check("mistakes come back with their line", wrong[0] and "eval:2" in wrong[1], wrong)
check("syntax errors too", result(call("run_lua", bot=a, code="for"))[0])
endless = result(call("run_lua", bot=a, code="while true do end", timeout_ms=5000))
check("endless loops end", endless[0] and "too long" in endless[1], endless)

listening = call("run_lua", bot=b, code="bots.receive(20000).message.word")
time.sleep(1)
check("bots talk", result(call("run_lua", bot=a, code=f"bots.send('{b}', {{ word = 'hello' }})")) == (False, "1"))
check("and hear", result(listening) == (False, '"hello"'))

slow = result(call("run_lua", bot=a, code="sdk.waitForTicks(4) return 'done'", timeout_ms=500))
time.sleep(3)
check("late results are kept", "still running" in slow[1] and 'late result: "done"' in result(call("read_log", bot=a))[1], slow)
result(call("run_lua", bot=a, code="spawn(function() while true do print('tick') sdk.waitForTicks(1) end end)"))
time.sleep(1.5)
result(call("stop_scripts", bot=a))
first = result(call("read_log", bot=a))[1]
time.sleep(1.5)
check("scripts stop", "tick" in first and "tick" not in result(call("read_log", bot=a))[1], first)

failed, image = result(call("screenshot", bot=a))
picture = base64.b64decode(image["data"]) if not failed else b""
check(f"screenshot of {len(picture) // 1024} KiB", picture.startswith(b"\x89PNG"), image)
if len(sys.argv) > 1:
    pathlib.Path(sys.argv[1]).write_bytes(picture)
check("list", a in result(call("list_bots"))[1])
check("log out", not result(call("stop_bot", bot=a))[0] and result(call("run_lua", bot=a, code="1"))[0])
server.stdin.close()
check("end cleanly", server.wait(10) == 0)
