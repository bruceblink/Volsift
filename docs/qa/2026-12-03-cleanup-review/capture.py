"""Capture the selected test window without crop or redraw."""
import hashlib,json,pathlib,subprocess,sys,os
root=pathlib.Path("/home/sprite/diskloom-cleanup-review-qa-20261203")
name=sys.argv[1]
assert name.replace("-","").isalnum(), "Use an ASCII evidence name"
window=(root/"native-window.id").read_text().strip()
env=dict(os.environ,DISPLAY=":100")
target=root/(name+".png")
subprocess.run(["import","-window",window,str(target)],env=env,check=True,timeout=15)
subprocess.run(["magick",str(target),"-quality","82",str(root/(name+".jpg"))],check=True,timeout=15)
dimensions=subprocess.check_output(["identify","-format","%wx%h",str(target)],text=True).strip()
entry={"file":name+".jpg","dimensions":dimensions,"original_png_sha256":hashlib.sha256(target.read_bytes()).hexdigest(),"sha256":hashlib.sha256((root/(name+".jpg")).read_bytes()).hexdigest()}
with (root/"captures.jsonl").open("a") as out: out.write(json.dumps(entry)+"\n")
print(json.dumps(entry))
