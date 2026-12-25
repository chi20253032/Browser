#!/usr/bin/env python3
"""Checks "hand everything over" on a phone: `free.py PAGE android|ios` writes calls for the stand-in computer to
descriptor 3 and reads its answers from hub.txt."""
import json, os, re, sys, time

page, kind = sys.argv[1:3]
calls = os.fdopen(3, "w")
seen = 0


def call(tool, _want=None, **args):
    global seen
    calls.write(f"{tool} {json.dumps(args, ensure_ascii=False)}\n")
    calls.flush()
    for _ in range(600):
        lines = [l for l in open("hub.txt", encoding="utf-8") if l.startswith("browser_")]
        if len(lines) > seen and lines[seen].endswith("\n"):
            text = lines[seen].split(": ", 1)[1].strip()
            seen += 1
            print(tool, json.dumps(args, ensure_ascii=False)[:120], "=>", text[:400], flush=True)
            if _want and not re.search(_want, text):
                sys.exit(f"expected {_want}")
            return text
        time.sleep(0.1)
    sys.exit("no answer:\n" + open("hub.txt", encoding="utf-8").read())


text = call("browser_open", "試験", urls=[page])
tab = int(re.search(r"タブ(\d+)", text).group(1))
ref = lambda name: int(re.search(rf'\[(\d+) \w+ "{name}"', text).group(1))
do = lambda want, *steps: call("browser_do", want, tab=tab, steps=list(steps))
do("確認「本当に削除しますか」→ キャンセル.*", {"do": "click", "ref": ref("削除")})
do("削除した", {"do": "click", "ref": ref("削除"), "dialog": "ok"})
do("名前:しずく", {"do": "click", "ref": ref("名前"), "dialog": "ok", "answer": "しずく"})
answer = do("user=taro pass長さ=7", {"do": "type", "ref": ref("ユーザー名"), "text": "taro"},
            {"do": "type", "ref": ref("パスワード"), "text": "zzz9zzz"}, {"do": "click", "ref": ref("ログイン")})
assert "zzz9zzz" not in answer
do("新しいタブ", {"do": "click", "ref": ref("別タブ")})
do("保護されていないページ", {"do": "login"})
call("browser_control", r"free\.html", do="tabs")
call("browser_control", "試験", do="history")
call("browser_control", do="bookmark", url=page, title="試験")
call("browser_control", r"free\.html", do="bookmarks")
call("browser_control", do="set", name="reduceMotion", value=True)
call("browser_control", '"reduceMotion":true', do="settings")
call("browser_control", "始めました", do="download", tab=tab, url=page)
for _ in range(20):
    time.sleep(1)
    if "free" in (files := call("browser_control", do="files")):
        break
name = re.search(r"free[^ ]*", files).group(0)
do("添付 free", {"do": "file", "ref": ref("添付"), "text": name})
do("変化|試験", {"do": "reload"})
call("browser_open", "試験", urls=[page + "?p"], private=True)
call("browser_control", "プライベート", do="tabs")
call("browser_control", do="show", tab=tab)
call("browser_current", "試験")
call("browser_close", "閉じました", tabs=[tab])
call("browser_control", r"\d+", do="reopen")
front = next(l for l in call("browser_control", do="tabs").split(" / ") if "（前に出ている）" in l)
call("browser_look", "picture", tab=int(front.split()[0]))
print("all well")
