#!/usr/bin/env python3
"""Package a local STH Factory build with its corresponding dependency notices."""
import argparse
import json
from pathlib import Path
import platform
import shutil
import tempfile
import tomllib

from bundle import (GNU_NOTICES, TARGETS, TARGET_PLATFORMS, archive_tree, checked_name,
                    dependency_notices, metadata_for, sha256)

ROOT = Path(__file__).resolve().parents[2]


def native_target():
    system = {'Darwin': 'macos', 'Windows': 'windows', 'Linux': 'linux'}[platform.system()]
    machine = {'amd64': 'x86_64', 'arm64': 'aarch64'}.get(platform.machine().lower(), platform.machine().lower())
    return TARGETS[system, machine]


def package(repo, directory, output, target, metadata):
    version = checked_name(tomllib.loads((repo / 'Cargo.toml').read_text(encoding='utf-8'))['workspace']['package']['version'])
    system, arch = TARGET_PLATFORMS[target]
    name = f'sth-factory-{version}-{system}-{arch}'
    if target != TARGETS[system, arch]:
        name += '-' + target.rsplit('-', 1)[1]
    extension = '.exe' if system == 'windows' else ''
    files = [directory / (cli + extension) for cli in ('sth-factory', 'sth-dsh')]
    licenses = [repo / 'LICENSE', repo / 'crates/sth-factory/LICENSE']
    toolchain = []
    if target.endswith('windows-gnu'):
        toolchain = [repo / 'scripts/rust/notices/windows-gnu' / item for item in GNU_NOTICES]
    if output.exists() or output.is_symlink():
        raise ValueError('Specify a new output directory')
    for path in [*files, *licenses, *toolchain]:
        if not path.is_file() or path.is_symlink():
            raise ValueError(f'Missing or linked package input: {path.name}')
    output.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        stage = Path(tmp) / 'dist'
        payload = stage / name
        payload.mkdir(parents=True)
        for binary in files:
            dest = payload / binary.name
            shutil.copyfile(binary, dest)
            dest.chmod(0o755)
        for path, dest in zip(licenses, ['LICENSE', 'LICENSE-rust'], strict=True):
            shutil.copyfile(path, payload / dest)
        if toolchain:
            folder = payload / 'toolchain-notices/windows-gnu'
            folder.mkdir(parents=True)
            for path in toolchain:
                shutil.copyfile(path, folder / path.name)
        dependency_notices(payload, metadata, repo, target)
        build = {'target': target, 'version': version, 'signed': False, 'providers_bundled': False,
                 'binaries_sha256': {f.name: sha256(payload / f.name) for f in files},
                 'toolchain_notices_sha256': {f.name: sha256(f) for f in toolchain},
                 'components_sha256': sha256(payload / 'COMPONENTS.json')}
        (payload / 'BUILD.json').write_text(json.dumps(build, indent=2) + '\n', encoding='utf-8', newline='\n')
        prefix = '.\\sth-factory.exe' if system == 'windows' else './sth-factory'
        (payload / 'START-HERE.txt').write_text(
            f'STH Factory {version}\n\n'
            f'{prefix} demo --output example\n\n'
            'FR\nOuvre un terminal dans ce dossier. Lance la commande ci-dessus puis ouvre example/review.html.\n'
            'Git est requis. La démo fonctionne sans compte. Le dossier example doit être nouveau.\n'
            'Pour ton dépôt, vérifie les commandes et les autorisations avant de lancer un plan.\n\n'
            'EN\nRun the command above in this directory, then open example/review.html.\n'
            'Git is required. The demo needs no account. Choose a new directory each time.\n'
            'Review grants and commands before running on your own repository.\n\n'
            'sth-dsh is an optional adapter. No model or provider CLI is bundled.\n'
            'No distribution signing or notarization. See BUILD.json, COMPONENTS.json and THIRD_PARTY_LICENSES.txt.\n',
            encoding='utf-8', newline='\n')
        archive = archive_tree(payload, 'tar.gz' if system == 'linux' else 'zip', (p.name for p in files))
        (stage / 'SHA256SUMS').write_text(f'{sha256(archive)}  {archive.name}\n', encoding='ascii', newline='\n')
        stage.rename(output)
    return output / archive.name


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir', type=Path)
    parser.add_argument('--target', choices=sorted(TARGET_PLATFORMS))
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    target = args.target or native_target()
    default = (ROOT / 'target' / target if args.target else ROOT / 'target') / 'release'
    print(package(ROOT, args.bin_dir or default, args.output, target, metadata_for(ROOT, target)).resolve())


if __name__ == '__main__':
    main()
