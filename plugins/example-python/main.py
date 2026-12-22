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
    req = json.loads(sys.stdin.readline() or "{}")
    fn = METHODS.get(req.get("method"))
    try:
        if fn is None:
            raise ValueError(f"unsupported method {req.get('method')}")
        out = {"result": fn(req.get("params") or {})}
    except Exception as e:  # report errors to the app instead of crashing
        out = {"error": str(e)}
    sys.stdout.write(json.dumps(out, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
