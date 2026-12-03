from pathlib import Path
import hashlib, json
here=Path(__file__).resolve().parent
manifest_path=here/'probe-manifest.json'
if not manifest_path.exists():
    manifest_path=here/'adapter-probe-manifest.json'
manifest=json.loads(manifest_path.read_text())
probe=Path(manifest['probe_directory'])
source=Path(manifest['source_worktree'])
for label,base in [('source_sha256',source),('probe_sha256',probe)]:
    for name,expected in manifest[label].items():
        path=base/name
        assert path.is_file(), f'Missing {label}: {name}'
        actual=hashlib.sha256(path.read_bytes()).hexdigest()
        assert actual==expected, f'Stale {label}: {name}; recreate the isolated probe from current source'
print('Source and probe hashes match the prepared snapshot.')
