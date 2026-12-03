"""Create only this task's deterministic test fixture. Never overwrites files."""
import hashlib, json, pathlib
root=pathlib.Path("/home/sprite/diskloom-cleanup-review-qa-20261203")
fixture=root/"fixture"/"清理预览 独立测试"
fixture.mkdir(parents=True,exist_ok=True)
for index in range(1,25):
    project=fixture/f"project-{index:02d}"
    project.mkdir(exist_ok=True)
    dependency=index%2==1
    child=project/("node_modules" if dependency else "target")
    child.mkdir(exist_ok=True)
    for path,data in [(project/("package.json" if dependency else "Cargo.toml"), b"{}\n" if dependency else b'[package]\nname = "fixture"\nversion = "0.1.0"\n'),(child/"fixture-data.bin",bytes([index])*(index*1024))]:
        if path.exists():
            assert path.read_bytes()==data, f"Existing fixture differs: {path}"
        else:
            with path.open("xb") as handle: handle.write(data)
manifest={str(p.relative_to(fixture)):{"bytes":p.stat().st_size,"sha256":hashlib.sha256(p.read_bytes()).hexdigest()} for p in sorted(fixture.rglob("*")) if p.is_file()}
before=root/"fixture-manifest-before.json"
if before.exists(): assert json.loads(before.read_text())==manifest,"Fixture baseline mismatch"
else: before.write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+"\n")
(root/"fixture-root.txt").write_text(str(fixture)+"\n")
print(json.dumps({"fixture":str(fixture),"files":len(manifest),"expected_findings":24,"expected_logical_bytes":sum(range(1,25))*1024,"categories":{"dependency":12,"artifact":12}},ensure_ascii=False))
