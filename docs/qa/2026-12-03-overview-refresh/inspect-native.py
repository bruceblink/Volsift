"""Inspect the exact isolated application window and accessible buttons."""
import json,os,pathlib,subprocess,sys
root=pathlib.Path("/home/sprite/diskloom-overview-refresh-qa-20261203")
os.environ.update(json.loads((root/"native-session.json").read_text()))
pid=int((root/"native-app.pid").read_text())
ids=subprocess.run(["xdotool","search","--onlyvisible","--pid",str(pid)],capture_output=True,text=True).stdout.split()
if not ids:
    ids=subprocess.run(["xdotool","search","--onlyvisible","--name","Diskloom"],capture_output=True,text=True).stdout.split()
for wid in ids:
    info=subprocess.run(["xdotool","getwindowgeometry","--shell",wid],capture_output=True,text=True).stdout
    print(wid, info, flush=True)
    geo=dict(line.split("=",1) for line in info.splitlines() if "=" in line)
    if int(geo.get("WIDTH","0"))>=900 and int(geo.get("HEIGHT","0"))>=600:
        (root/"native-window.id").write_text(wid)
        break
try:
    import pyatspi
    results=[]
    def visit(node,depth=0):
        if depth>9: return
        try:
            name=node.name
            role=node.getRoleName()
            rect=node.queryComponent().getExtents(pyatspi.DESKTOP_COORDS)
            states=[str(x) for x in node.getState().getStates()]
            if name and rect.width>0 and rect.height>0:
                results.append({"name":name,"role":role,"bounds":[rect.x,rect.y,rect.width,rect.height],"states":states})
        except Exception: pass
        for child in node:
            if child is not None: visit(child,depth+1)
    visit(pyatspi.Registry.getDesktop(0))
    (root/"native-accessibility.json").write_text(json.dumps(results,ensure_ascii=False,indent=2))
    for x in results:
        if any(t in x["name"] for t in ["刷新","选择扫描目录","开始只读扫描","容量快照","任务开始","任务结束","耗时","合成报告"]):
            print(json.dumps(x,ensure_ascii=False))
except Exception as e:
    print("Accessibility inspection:",e)
