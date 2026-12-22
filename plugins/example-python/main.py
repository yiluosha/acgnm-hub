"""ACGNM Hub provider plugin example.

Protocol: the app runs `command` from plugin.json in this folder, writes ONE JSON line to stdin,
and reads ONE JSON line from stdout:

  request:  {"method": "resolve" | "list" | "search" | "download", "params": {...}}
  response: {"result": ...}   or   {"error": "message"}

Methods
  resolve  params {"url"}          -> {"uri": str, "title": str, "headers": [[k, v], ...], "externalPage": bool}
  list     params {"url"}          -> [RemoteItem, ...]   (episodes of a series / playlist; used for 自動抓新集數)
  search   params {"query"}        -> [RemoteItem, ...]
  download params {"item", "dir"}  -> "C:/path/to/saved/file.mkv"

RemoteItem: {"guid": str (stable id), "title": str, "url": str, "downloadUrl": str|null,
             "episode": float|null, "season": int|null, "published": unix_seconds|null,
             "duration": seconds|null, "thumbnail": str|null}

Both lines are UTF-8. Print nothing else that starts with "{" to stdout; use stderr for debugging.

Only use sources you're allowed to use. Don't circumvent DRM, paywalls or ads.
"""
import json
import sys


def resolve(params):
    url = params["url"]
    # A real plugin would look up the actual stream URL here.
    return {"uri": url, "title": "Example video", "headers": [["Referer", "https://example.org/"]], "externalPage": False}


def list_items(params):
    base = params["url"].rstrip("/")
    return [
        {"guid": f"ex-{n}", "title": f"Example Show - {n:02d}", "url": f"{base}/ep{n}.mp4", "episode": n}
        for n in range(1, 4)
    ]


def search(params):
    q = params["query"]
    return [{"guid": "ex-search-1", "title": f"Result for {q}", "url": "https://example.org/watch/1"}]


METHODS = {"resolve": resolve, "list": list_items, "search": search}


def main():
    # Python on Windows would use the system code page here, which garbles or rejects most titles.
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    try:
        req = json.loads(sys.stdin.readline() or "{}")
        fn = METHODS.get(req.get("method"))
        if fn is None:
            raise ValueError(f"unsupported method {req.get('method')}")
        out = {"result": fn(req.get("params") or {})}
    except Exception as e:  # report errors to the app instead of crashing
        out = {"error": str(e)}
    print(json.dumps(out))  # non-ASCII text goes out as \uXXXX, which is safe in any encoding


if __name__ == "__main__":
    main()
