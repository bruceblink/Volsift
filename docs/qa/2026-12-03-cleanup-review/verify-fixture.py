"""Compare full fixture path, length and content inventory against baseline."""
import hashlib,json,pathlib,sys
root=pathlib.Path("/home/sprite/diskloom-cleanup-review-qa-20261203")
fixture=pathlib.Path((root/"fixture-root.txt").read_text().strip())
before=json.loads((root/"fixture-manifest-before.json").read_text())
after={str(p.relative_to(fixture)):{"bytes":p.stat().st_size,"sha256":hashlib.sha256(p.read_bytes()).hexdigest()} for p in sorted(fixture.rglob("*")) if p.is_file()}
result={"files_before":len(before),"files_after":len(after),"unchanged":before==after,"missing":sorted(before.keys()-after.keys()),"added":sorted(after.keys()-before.keys()),"changed":sorted(p for p in before.keys()&after.keys() if before[p]!=after[p])}
(root/"fixture-integrity.json").write_text(json.dumps(result,ensure_ascii=False,indent=2)+"\n")
print(json.dumps(result,ensure_ascii=False))
sys.exit(0 if result["unchanged"] else 1)
