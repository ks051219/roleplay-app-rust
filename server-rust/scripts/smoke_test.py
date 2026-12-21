import json,os,sys,urllib.request,urllib.error,time
B=os.environ.get("SMOKE_BASE","http://127.0.0.1:18789")
MOCK_BASE=os.environ.get("MOCK_BASE","")
def call(method,path,body=None,token=None,raw=False):
    data=None if body is None else json.dumps(body).encode()
    req=urllib.request.Request(B+path,data=data,method=method)
    if data: req.add_header("Content-Type","application/json")
    if token: req.add_header("Authorization","Bearer "+token)
    try:
        with urllib.request.urlopen(req,timeout=25) as r:
            txt=r.read().decode()
            return r.status,(txt if raw else (json.loads(txt) if txt else {}))
    except urllib.error.HTTPError as e:
        return e.code,e.read().decode()
st,login=call("POST","/api/auth/login",{"username":"admin","password":"testpass"}); tok=login["token"]; print("login",st)
st,c=call("POST","/api/characters",{"name":"最终测试","age":25,"seed":{"identity":"测试","traits":["温柔"],"speech_style":"轻声","boundaries":"不撒谎","user_relation":"朋友"}},tok); cid=c.get("id"); print("create",st,cid,c)
checks=[]
def chk(name,ok,extra=""):
    checks.append(ok); print(("PASS " if ok else "FAIL ")+name+(" "+str(extra)[:180] if extra else ""))
def chat(cid, content, client_id):
    req=urllib.request.Request(B+"/api/chat/%s/messages"%cid,data=json.dumps({"content":content,"client_msg_id":client_id,"mode":"chat"}).encode(),method="POST",headers={"Content-Type":"application/json","Authorization":"Bearer "+tok})
    try:
        with urllib.request.urlopen(req,timeout=25) as resp:
            return resp.status, resp.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()
st,r=call("PATCH","/api/characters/%s"%cid,{"name":"最终测试改名"},tok); chk("character rename only",st==200 and r.get("name")=="最终测试改名" and r.get("age")==25,r)
st,r=call("PATCH","/api/characters/%s"%cid,{},tok); chk("patch empty rejected",st==422,r)
st,r=call("PATCH","/api/characters/%s"%cid,{"unexpected":123},tok); chk("patch unknown field rejected",st==422,r)
st,r=call("PATCH","/api/characters/%s"%cid,{"nsfw_enabled":"yes"},tok); chk("patch bad bool rejected",st==422,r)
try:
    req0=urllib.request.Request(B+"/api/characters/%s"%cid,data=b"",method="PATCH",headers={"Content-Type":"application/json","Authorization":"Bearer "+tok})
    with urllib.request.urlopen(req0,timeout=10) as rr0: zcode=rr0.status
except urllib.error.HTTPError as e0: zcode=e0.code
chk("patch zero-byte json rejected",zcode==422,("status",zcode))
st,r=call("GET","/api/characters/%s/growth"%cid,token=tok); chk("growth",st==200 and r.get("relation_stage")=="初识",r)
st,r=call("POST","/api/characters/%s/growth/goals"%cid,{"title":"目标","detail":"测试","status":"active","progress":10},tok); chk("goal",st in (200,201),r)
st,r=call("POST","/api/characters/%s/growth/events"%cid,{"title":"事件","detail":"发生","kind":"warmth","save_memory":True},tok); chk("event",st in (200,201),r)
st,r=call("POST","/api/characters/%s/growth/anchors"%cid,{"field":"traits","value":"温柔","locked":True},tok); chk("anchor",st==200,r)
st,r=call("POST","/api/characters/%s/growth/branch"%cid,{},tok); chk("branch",st in (200,201) and "character_id" in r,r)
st,r=call("POST","/api/characters/%s/growth/reset"%cid,{},tok); chk("reset",st==200 and r.get("persona_reset") is True,r)
st,r=call("POST","/api/characters/%s/growth/training-events"%cid,{"field":"traits","value":"新特质","evidence_memory_ids":["nonexistent"]},tok); chk("training missing evidence rejected",st==422,("status",st,str(r)[:120]))
# world
st,r=call("POST","/api/characters/%s/world-entries"%cid,{"uid":"blue1","keys":[],"content":"世界观：临海城市。","constant":True,"position":100,"scan_depth":4},tok); chk("world create",st in (200,201),r)
st,r=call("POST","/api/characters/%s/world-entries"%cid,{"uid":"green1","keys":["雨伞"],"content":"雨伞是定情物。","constant":False,"position":101,"scan_depth":4},tok); chk("world green",st in (200,201),r)
st,r=call("POST","/api/characters/%s/world-entries/preview"%cid,{"messages":["借我雨伞"]},tok); chk("world preview",st==200 and len(r.get("entries",[]))==1,r)
st,e=call("POST","/api/characters/%s/world-entries"%cid,{"uid":"nfkc1","keys":["ABC"],"content":"全角匹配测试","constant":False,"position":102,"scan_depth":4},tok); eid=e.get("id")
st,pr=call("POST","/api/characters/%s/world-entries/preview"%cid,{"messages":["ＡＢＣ"]},tok)
nfkc_ok=any(x.get("uid")=="nfkc1" and x.get("matched_keys")==["ABC"] and x.get("matched_message_indexes")==[0] for x in pr.get("entries",[]))
chk("world preview NFKC + indexes",st==200 and nfkc_ok and pr.get("approx_tokens",0)>0,pr)
if eid: call("DELETE","/api/characters/%s/world-entries/%s"%(cid,eid),token=tok)
st,r=call("POST","/api/characters/%s/world-entries/preview"%cid,{"messages":["借我雨伞"]},tok); chk("world preview",st==200 and len(r.get("entries",[]))==1 and r.get("entries",[{}])[0].get("matched_message_indexes")==[0] and "dropped" in r and "approx_tokens" in r,r)
st,be=call("POST","/api/characters/%s/world-entries"%cid,{"uid":"big1","keys":["超预算"],"content":"这是一段非常长的世界书内容用来验证服务端预算会整条丢弃而不是无限注入。","constant":False,"position":103,"scan_depth":4},tok); beid=be.get("id")
st,bp=call("POST","/api/characters/%s/world-entries/preview"%cid,{"messages":["超预算"]},tok)
b_ok=st==200 and not bp.get("entries") and any(d.get("uid")=="big1" and d.get("position")==103 and d.get("approx_tokens",0)>0 and set(d.keys())=={"uid","position","approx_tokens"} for d in bp.get("dropped",[]))
chk("world preview budget dropped contract",b_ok,bp)
if beid: call("DELETE","/api/characters/%s/world-entries/%s"%(cid,beid),token=tok)
# settings/personas
st,r=call("PATCH","/api/settings",{"nsfw_global_enabled":True,"nsfw_jailbreak_mode":"standard"},tok); chk("settings patch",st==200 and r.get("nsfw_global_enabled") is True,r)
st,r=call("POST","/api/characters/%s/growth/training-events"%cid,{"field":"traits","value":"新特质","evidence_memory_ids":["mem_dummy"]},tok); chk("training missing evidence 422",st==422,("status",st,str(r)[:100]))
# memory create/lock versions
st,mm2=call("POST","/api/characters/%s/memories"%cid,{"type":"experience","content":"手动锁定版本测试","keywords":["版本测试"],"aliases":[],"confidence":0.6,"importance":0.5},tok)
mid2=mm2.get("id") if isinstance(mm2,dict) else None
st,vs=call("GET","/api/memories/%s/versions"%mid2,token=tok) if mid2 else (0,{})
chk("memory create writes version",st==200 and len(vs.get("items",[]))==1,("status",st,"versions",len(vs.get("items",[])) if isinstance(vs,dict) else vs))
st,r=call("POST","/api/memories/%s/lock"%mid2,{},tok)
st,vs=call("GET","/api/memories/%s/versions"%mid2,token=tok)
chk("memory lock writes version",st==200 and len(vs.get("items",[]))>=2,("status",st,"versions",len(vs.get("items",[]))))
st,ma=call("POST","/api/characters/%s/memories"%cid,{"type":"cognition","content":"我不喜欢猫，我喜欢狗","keywords":["猫","狗"],"aliases":[],"confidence":0.7},tok)
st,mb=call("POST","/api/characters/%s/memories"%cid,{"type":"cognition","content":"我不喜欢狗，我喜欢猫","keywords":["猫","狗"],"aliases":[],"confidence":0.7},tok)
st,mc=call("POST","/api/characters/%s/memories"%cid,{"type":"cognition","content":"今天天气真好","keywords":["共同词"],"aliases":[],"confidence":0.7},tok)
st,md=call("POST","/api/characters/%s/memories"%cid,{"type":"cognition","content":"她喜欢喝可可","keywords":["共同词"],"aliases":[],"confidence":0.7},tok)
st,rev=call("GET","/api/characters/%s/memories/review"%cid,token=tok)
ma_id=ma.get("id"); mb_id=mb.get("id"); mc_id=mc.get("id"); md_id=md.get("id")
pair_dup=any({d.get("a",{}).get("id"),d.get("b",{}).get("id")}=={ma_id,mb_id} for d in rev.get("duplicates",[])) if isinstance(rev,dict) else False
pair_noise=any({x.get("a",{}).get("id"),x.get("b",{}).get("id")}=={mc_id,md_id} for x in rev.get("contradictions",[])) if isinstance(rev,dict) else True
chk("memory review order-swap + keyword noise",st==200 and not pair_dup and not pair_noise,("status",st,"dup",pair_dup,"noise",pair_noise))
def mk_mem(content,keywords):
    return call("POST","/api/characters/%s/memories"%cid,{"type":"cognition","content":content,"keywords":keywords,"aliases":[],"confidence":0.7},tok)[1]
def rev_pair(rev, kind, id1, id2):
    arr=rev.get(kind,[]) if isinstance(rev,dict) else []
    return any({x.get("a",{}).get("id"),x.get("b",{}).get("id")}=={id1,id2} for x in arr)
dup_a=mk_mem("周末去海边看日出",["海边"]); dup_b=mk_mem("周末去海边看日出",["海边"])
con_a=mk_mem("她喜欢风筝",["风筝"]); con_b=mk_mem("她不喜欢风筝",["风筝"])
neg_a=mk_mem("她不可不喜欢兔子",["兔子"]); neg_b=mk_mem("她喜欢兔子",["兔子"])
owl_a=mk_mem("树上没有猫头鹰",["猫"]); owl_b=mk_mem("我喜欢猫",["猫"])
food_a=mk_mem("她买了猫粮",["猫"]); food_b=mk_mem("我不喜欢猫",["猫"])
st,rev2=call("GET","/api/characters/%s/memories/review"%cid,token=tok)
dup_pos=rev_pair(rev2,"duplicates",dup_a["id"],dup_b["id"])
contra_pos=rev_pair(rev2,"contradictions",con_a["id"],con_b["id"])
neg_compatible=not rev_pair(rev2,"contradictions",neg_a["id"],neg_b["id"])
owl_blocked=not rev_pair(rev2,"contradictions",owl_a["id"],owl_b["id"])
food_conflict=rev_pair(rev2,"contradictions",food_a["id"],food_b["id"])
chk("memory review positive cases",st==200 and dup_pos and contra_pos and neg_compatible and owl_blocked and food_conflict,("status",st,"dup",dup_pos,"contra",contra_pos,"neg",neg_compatible,"owl",owl_blocked,"food",food_conflict))
# prepare observed memory for real persona aggregation
st,obs0=call("POST","/api/characters/%s/memories"%cid,{"type":"cognition","content":"雨天借伞","keywords":["雨伞","记忆测试"],"aliases":[],"confidence":0.9,"importance":0.7},tok)
obs0id=obs0.get("id")
st,ed=call("PATCH","/api/memories/%s"%obs0id,{"content":"她记得雨天借伞","keywords":["雨伞","记忆测试"],"aliases":[],"source_turns":["turnA","turnB"],"confidence":0.9,"importance":0.7},tok)
obsid=ed.get("memory",{}).get("id") if isinstance(ed,dict) else None
chk("observed memory prepared",st==200 and ed.get("memory",{}).get("status")=="observed",("status",st,str(ed)[:160]))
st,pbefore=call("GET","/api/characters/%s/persona"%cid,token=tok); v_before=pbefore.get("version",0) if isinstance(pbefore,dict) else 0

# chat SSE
req=urllib.request.Request(B+"/api/chat/%s/messages"%cid,data=json.dumps({"content":"今天下雨了，借我雨伞好吗","client_msg_id":"final1","mode":"chat"}).encode(),method="POST",headers={"Content-Type":"application/json","Authorization":"Bearer "+tok})
try:
    with urllib.request.urlopen(req,timeout=25) as resp:
        sse=resp.read().decode(); code=resp.status
except urllib.error.HTTPError as e:
    sse=e.read().decode(); code=e.code
chk("chat sse", code==200 and "event: turn_start" in sse and "event: done" in sse and "event: delta" in sse, ("status",code,sse[-220:]))
time.sleep(2)
st,r=call("GET","/api/characters/%s/memories?limit=10"%cid,token=tok); chk("memory after extraction",st==200 and len(r.get("items",[]))>=1,("status",st,"count",len(r.get("items",[])) if isinstance(r,dict) and "items" in r else str(r)[:100]))
persona_after={}
for _ in range(120):
    st,r=call("GET","/api/characters/%s/persona"%cid,token=tok)
    if st==200 and r.get("version",0)>v_before:
        persona_after=r; break
    time.sleep(0.25)
ev_all=[]
for item in persona_after.get("items",[]):
    ev_all.extend(item.get("evidence_ids",[]))
chk("persona aggregate worker real e2e", bool(persona_after) and persona_after.get("version",0)>v_before and obsid in ev_all, ("before",v_before,"after",persona_after.get("version"),"evidence",ev_all,"body",str(persona_after)[:180]))
st,r=call("GET","/api/characters/%s/jobs"%cid,token=tok) if False else (0,None)
st,r=call("GET","/api/jobs?character_id=%s"%cid,token=tok); pjobs=[j for j in (r.get("items",[]) if isinstance(r,dict) else []) if j.get("type")=="persona_aggregate" and j.get("status")=="done"]
chk("jobs listed + persona job done",st==200 and len(r.get("items",[]))>=1 and len(pjobs)>=1,("status",st,"count",len(r.get("items",[])) if isinstance(r,dict) and "items" in r else str(r)[:100],"persona_done",len(pjobs)))
v_after=persona_after.get("version",0)
st,jb=call("GET","/api/jobs?character_id=%s"%cid,token=tok)
def job_counts(resp):
    items=resp.get("items",[]) if isinstance(resp,dict) else []
    mem_done=sum(1 for j in items if j.get("type")=="memory_extract" and j.get("status")=="done")
    per_done=sum(1 for j in items if j.get("type")=="persona_aggregate" and j.get("status")=="done")
    return mem_done,per_done
mem_before,per_before=job_counts(jb)
call("POST","/api/characters/%s/growth/goals"%cid,{"title":"追加目标","detail":"不应触发同步人格写入","status":"active","progress":0},tok)
code,sse2=chat(cid,"今天下雨了，借我雨伞好吗","final2")
barrier_ok=False
for _ in range(160):
    st,jj=call("GET","/api/jobs?character_id=%s"%cid,token=tok)
    md,pd=job_counts(jj)
    if md>mem_before and pd>per_before:
        barrier_ok=True; break
    time.sleep(0.05)
st,p2=call("GET","/api/characters/%s/persona"%cid,token=tok)
ev2=[]
for item in (p2.get("items",[]) if isinstance(p2,dict) else []): ev2.extend(item.get("evidence_ids",[]))
chk("no sync persona write + evidence preserved",code==200 and barrier_ok and st==200 and p2.get("version")==v_after and obsid in ev2,("barrier",barrier_ok,"version",v_after,p2.get("version"),"evidence",obsid in ev2))
# concurrent anchor lock while persona worker is delayed
st,cc=call("POST","/api/characters",{"name":"并发测试","age":25,"seed":{"identity":"测试","traits":["温柔"],"speech_style":"轻声","boundaries":"不撒谎","user_relation":"朋友"}},tok); ccid=cc.get("id")
st,m0=call("POST","/api/characters/%s/memories"%ccid,{"type":"cognition","content":"SLOW_PERSONA 雨天借伞","keywords":["雨伞","记忆测试"],"confidence":0.9,"importance":0.7},tok); m0id=m0.get("id")
st,edc=call("PATCH","/api/memories/%s"%m0id,{"content":"SLOW_PERSONA 她记得雨天借伞","keywords":["雨伞","记忆测试"],"source_turns":["turnC","turnD"],"confidence":0.9,"importance":0.7},tok)
obscid=edc.get("memory",{}).get("id") if isinstance(edc,dict) else None
st,pb=call("GET","/api/characters/%s/persona"%ccid,token=tok); vcc_before=pb.get("version",0) if isinstance(pb,dict) else 0
code,sse3=chat(ccid,"今天下雨了，借我雨伞好吗","conc1")
seen_running=False
for _ in range(160):
    st,jc=call("GET","/api/jobs?character_id=%s"%ccid,token=tok)
    if st==200 and any(j.get("type")=="persona_aggregate" and j.get("status")=="running" for j in jc.get("items",[])):
        seen_running=True; break
    time.sleep(0.05)
st,ar=call("POST","/api/characters/%s/growth/anchors"%ccid,{"field":"traits","value":"温柔","locked":True},tok)
anchor_ver=ar.get("version",0) if isinstance(ar,dict) else 0
pf={}
for _ in range(120):
    st,pf0=call("GET","/api/characters/%s/persona"%ccid,token=tok)
    if st==200 and pf0.get("version",0)>anchor_ver:
        pf=pf0; break
    time.sleep(0.2)
locked_kept=any(i.get("field")=="traits" and i.get("value")=="温柔" and i.get("status")=="locked" for i in pf.get("items",[]))
st,g=call("GET","/api/characters/%s/growth"%ccid,token=tok); anchors_ok=isinstance(g,dict) and "温柔" in (g.get("anchors") or [])
chk("persona worker keeps concurrent locked anchor",code==200 and seen_running and st==200 and bool(pf) and locked_kept and anchors_ok,("running_seen",seen_running,"anchor_ver",anchor_ver,"final_ver",pf.get("version"),"locked",locked_kept,"anchors",anchors_ok))
if ccid: call("DELETE","/api/characters/%s"%ccid,token=tok)
# summaries/diaries generate
st,r=call("POST","/api/characters/%s/summaries/generate"%cid,token=tok); chk("generate summary",st in (200,201) and r.get("source")=="ai" and isinstance(r.get("content"),str) and "前情提要" in r.get("content","") and not r.get("content","").lstrip().startswith("{"),("status",st,str(r)[:120]))
st,r=call("POST","/api/characters/%s/diaries/generate"%cid,token=tok); chk("generate diary",st in (200,201) and r.get("source")=="ai" and isinstance(r.get("content"),str) and "日记" in r.get("content","") and not r.get("content","").lstrip().startswith("{"),("status",st,str(r)[:120]))
# clear chat
st,r=call("DELETE","/api/characters/%s/chat"%cid,token=tok); chk("clear chat",st==200 and r.get("cleared") is True,r)
# age/nsfw gate
st,r=call("PATCH","/api/characters/%s"%cid,{"age":16,"nsfw_enabled":True},tok); chk("minor nsfw 409",st==409,("status",st,str(r)[:100]))
st,r=call("PATCH","/api/characters/%s"%cid,{"age":16},tok); chk("minor patch",st==200 and r.get("nsfw_locked") is True,("status",st,str(r)[:120]))
def mock_mode(empty):
    if not MOCK_BASE: return False
    mreq=urllib.request.Request(MOCK_BASE+"/__mode",data=json.dumps({"empty_probe":empty}).encode(),method="POST",headers={"Content-Type":"application/json"})
    with urllib.request.urlopen(mreq,timeout=5) as mr: mr.read()
    return True
mock_mode(True)
st,rn=call("POST","/api/providers/main/test?probe=chat",{},tok)
chk("provider chat probe rejects empty content",st==200 and rn.get("ok") is False and rn.get("probe")=="chat" and rn.get("error_code")=="bad_response",("status",st,str(rn)[:160]))
mock_mode(False)
st,r=call("POST","/api/providers/main/test?probe=chat",{},tok); chk("provider chat probe real request",st==200 and r.get("ok") is True and r.get("probe")=="chat",("status",st,str(r)[:160]))
st,r=call("POST","/api/auth/change-password",{"current_password":"testpass","new_password":"newpass123"},tok); chk("change password",st==200,r)
st,r=call("POST","/api/auth/login",{"username":"admin","password":"newpass123"}); chk("new login",st==200 and "token" in r)
tok=r.get("token") if isinstance(r,dict) else None
st,r=call("DELETE","/api/characters/%s"%cid,token=tok); chk("delete char",st==200 and r.get("deleted") is True,r)
print("RESULT",sum(1 for x in checks if x),"passed",sum(1 for x in checks if not x),"failed","total",len(checks))
sys.exit(0 if all(checks) else 1)
