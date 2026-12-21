import json, time, os, sys
MODE={"empty_probe":False}
INSTANCE_ID=os.environ.get("INSTANCE_ID","")
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

class H(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args): pass
    def do_GET(self):
        if self.path.rstrip('/').endswith('/models'):
            body = json.dumps({"data":[{"id":"mock-main"},{"id":"mock-ext"}], "instance_id": INSTANCE_ID}, separators=(",", ":")).encode()
            self.send_response(200); self.send_header("Content-Type","application/json"); self.end_headers(); self.wfile.write(body); return
        self.send_response(404); self.end_headers()
    def _json_reply(self, text):
        if not isinstance(text, str):
            text = json.dumps(text, ensure_ascii=False)
        self.send_response(200); self.send_header("Content-Type","application/json"); self.end_headers()
        self.wfile.write(json.dumps({"choices":[{"message":{"content":text}}]}, ensure_ascii=False).encode())
    def do_POST(self):
        n=int(self.headers.get("content-length","0")); raw=self.rfile.read(n)
        try: body=json.loads(raw)
        except Exception: body={}
        if self.path.rstrip('/').endswith('/__mode'):
            MODE["empty_probe"] = bool(body.get("empty_probe")) if isinstance(body, dict) else False
            self._json_reply({"mode": MODE}); return
        if body.get("stream"):
            self.send_response(200); self.send_header("Content-Type","text/event-stream"); self.end_headers()
            for p in ["收到，","这是聊天回复。\n<<<META{\"scene\":\"测试\",\"thought\":\"好的\"}META>>>"]:
                self.wfile.write(("data: "+json.dumps({"choices":[{"delta":{"content":p}}]},ensure_ascii=False)+"\n\n").encode()); self.wfile.flush(); time.sleep(0.05)
            self.wfile.write(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"); self.wfile.flush(); return
        msgs = body.get("messages", []) if isinstance(body, dict) else []
        sys_text = (msgs[0].get("content","") if msgs and isinstance(msgs[0],dict) else "") or ""
        user_texts = [m.get("content","") for m in msgs if isinstance(m,dict) and m.get("role")=="user"]
        if "前情提要整理器" in sys_text:
            self._json_reply("这是一段前情提要正文，只记录已经发生的事。"); return
        if "只输出日记正文" in sys_text:
            self._json_reply("今天的日记正文，记下今天发生的事和心情。"); return
        if any(isinstance(t,str) and t.strip()=="ping" for t in user_texts):
            self._json_reply("" if MODE.get("empty_probe") else "pong"); return
        try:
            inp=json.loads(msgs[1]["content"]) if len(msgs)>1 else {}
        except Exception:
            inp={}
        if isinstance(inp, dict) and "memory_ids" in inp and "memories" in inp:
            if any("SLOW_PERSONA" in (m.get("content","") or "") for m in (inp.get("memories") or []) if isinstance(m,dict)):
                time.sleep(2.5)
            mids = inp.get("memory_ids") or []
            items = [{"field":"traits","value":"温柔","confidence":0.95,"evidence_memory_ids":[mids[0]]}] if mids else []
            self._json_reply({"items":items}); return
        ops=[]
        try:
            tids=inp.get("turn_ids") or []
            candidates=inp.get("messages") or []
            mems=inp.get("memory_candidates") or []
            tid=tids[0] if tids else ""
            quote=""
            for m in candidates:
                if m.get("turn_id")==tid and m.get("role")=="user":
                    c=m.get("content","")
                    if "借我雨伞" in c: quote="借我雨伞"
                    else: quote=c[:6] if len(c)>=2 else c
                    break
            target=next((m for m in mems if m.get("status")=="observed" and m.get("type")=="cognition"), None)
            if tid and quote and target:
                ops=[{"op":"merge","target_id":target["id"],"type":target["type"],"content":"她记住了雨天和借伞",
                      "keywords":["雨伞","记忆测试"],"aliases":[],"evidence":{"quote":quote,"turn_id":tid},
                      "confidence":0.9,"importance":0.7}]
            elif tid and quote:
                ops=[{"op":"add","type":"cognition","content":"她记住了用户提到的事情。","keywords":["记忆测试","雨伞"],"aliases":[],"evidence":{"quote":quote,"turn_id":tid},"confidence":0.9,"importance":0.7}]
        except Exception:
            ops=[]
        if ops:
            self._json_reply({"ops":ops}); return
        # Unrecognized non-stream request: return empty content so probe/other tests cannot pass by accident.
        self._json_reply("")

srv = ThreadingHTTPServer(("127.0.0.1", int(os.environ.get("MOCK_PORT", "18800"))), H)
nonce = os.environ.get("READY_NONCE", "")
if nonce:
    print("READY " + nonce)
    sys.stdout.flush()
srv.serve_forever()
