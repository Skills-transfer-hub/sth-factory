"""Common, offline release utilities. Only package a previously reviewed staging tree."""
from datetime import datetime, timezone
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tarfile
import tomllib
from urllib.parse import quote
import zipfile


TARGETS = {
    ('macos', 'aarch64'): 'aarch64-apple-darwin',
    ('macos', 'x86_64'): 'x86_64-apple-darwin',
    ('windows', 'x86_64'): 'x86_64-pc-windows-msvc',
    ('windows', 'aarch64'): 'aarch64-pc-windows-msvc',
    ('linux', 'x86_64'): 'x86_64-unknown-linux-gnu',
    ('linux', 'aarch64'): 'aarch64-unknown-linux-gnu',
}
TARGET_PLATFORMS = {target: pair for pair, target in TARGETS.items()}
TARGET_PLATFORMS['x86_64-pc-windows-gnu'] = ('windows', 'x86_64')
GNU_NOTICES = ('COPYING.MinGW-w64', 'COPYING.MinGW-w64-runtime.txt', 'COPYING.MinGW-w64.txt',
               'COPYING.winpthreads', 'AUTHORS.MinGW-w64', 'COPYING.GCC', 'COPYING.GCC.RUNTIME',
               'SOURCES.json')


def sha256(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def metadata_for(repo, target):
    output = subprocess.run(['cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
                             '--filter-platform', target], cwd=repo, check=True, stdout=subprocess.PIPE)
    return json.loads(output.stdout)


def checked_name(name):
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_.+-]*', name):
        raise ValueError(f'Invalid release file name {name!r}')
    return name


def supplemental_notices():
    """Some crates publish their license at the workspace root only."""
    base = Path(__file__).parent / 'notices' / 'cargo'
    result = {}
    for group in json.loads((base / 'SOURCES.json').read_bytes()):
        entries = []
        for record in group['files']:
            source = base / checked_name(record['file'])
            if source.is_symlink() or sha256(source) != record['sha256']:
                raise ValueError(f'Supplemental notice changed: {source.name}')
            entries.append((source, checked_name(record['name']), record['source'], record.get('note')))
        for package in group['packages']:
            if package in result:
                raise ValueError(f'Duplicate notice for {package}')
            result[package] = entries
    return result


def notices_in(source, license_file):
    candidates = set()
    for path in source.rglob('*'):
        if (any(word in path.name.upper() for word in ('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'COPYRIGHT', 'AUTHORS'))
                or path.name.upper() in ('OFL.TXT', 'UFL.TXT')
                or ('fonts' in path.relative_to(source).parts and path.suffix.lower() == '.txt')):
            candidates.add(path)
    if license_file:
        candidates.add(source / license_file)
    for candidate in sorted(candidates):
        actual = candidate.resolve()
        if actual.is_file() and actual.is_relative_to(source) and not candidate.is_symlink():
            yield actual, actual.relative_to(source).as_posix(), None, None


def dependency_notices(destination, metadata, repo, target):
    """Ship a readable inventory, license texts and a path-free dependency graph."""
    destination, repo = Path(destination), Path(repo)
    resolved = {node['id']: node for node in metadata['resolve']['nodes']}
    members = set(metadata.get('workspace_members', []))
    packages = [item for item in metadata['packages'] if item['id'] in resolved]
    lock = repo / 'Cargo.lock'
    checksums = {}
    if lock.is_file():
        for item in tomllib.loads(lock.read_text(encoding='utf-8'))['package']:
            if 'checksum' in item:
                checksums[(item['name'], item['version'])] = item['checksum']
    purls = {p['id']: 'pkg:cargo/' + quote(p['name']) + '@' + quote(p['version']) for p in packages}
    lines = ['Resolved Cargo dependency inventory', f'Target: {target}', '',
             'Includes resolved build and development dependencies.',
             'The list is based on Cargo metadata. Check upstream terms before distribution.', '']
    extra = supplemental_notices()
    components = []
    for package in sorted(packages, key=lambda item: (item['name'], item['version'])):
        identifier = package['id']
        name, version = package['name'], package['version']
        key = checked_name(name + '-' + version)
        component = {'name': name, 'version': version, 'purl': purls[identifier],
                     'workspace': identifier in members, 'license': package.get('license'),
                     'dependencies': sorted(purls[k] for k in resolved[identifier].get('dependencies', []))}
        components.append(component)
        if identifier in members:
            continue
        if (package.get('source') or '').startswith('registry+'):
            component['download'] = f'https://crates.io/api/v1/crates/{name}/{version}/download'
            component['registry_archive_sha256'] = checksums[(name, version)]
        source = Path(package['manifest_path']).resolve().parent
        copied, notes = [], []
        for path, relative, url, note in [*notices_in(source, package.get('license_file')), *extra.get(key, [])]:
            output = destination / 'third-party' / key / relative
            output.parent.mkdir(parents=True, exist_ok=True)
            if output.exists() and sha256(output) != sha256(path):
                raise ValueError(f'Conflicting notices for {key}: {relative}')
            shutil.copyfile(path, output)
            record = {'file': output.relative_to(destination).as_posix(), 'sha256': sha256(output)}
            if url:
                record['source'] = url
                notes.append(url)
            if note:
                record['note'] = note
                notes.append(note)
            copied.append(record)
        component['notices'] = copied
        lines += [f'{name} {version}', f'License: {package.get("license") or "not declared"}',
                  f'Source: {package.get("repository") or package.get("source") or "local"}',
                  'Published source package: ' + component.get('download', 'see source above'),
                  'License/notice files: ' + (', '.join(c['file'] for c in copied) or 'check upstream release'),
                  *dict.fromkeys(notes), '']
    (destination / 'THIRD_PARTY_LICENSES.txt').write_text('\n'.join(lines), encoding='utf-8', newline='\n')
    inventory = {'schema': 1, 'target': target, 'components': components,
                 'cargo_lock_sha256': sha256(lock) if lock.exists() else None}
    (destination / 'COMPONENTS.json').write_text(json.dumps(inventory, indent=2) + '\n', encoding='utf-8', newline='\n')


def archive_tree(payload, kind, executables=()):
    """Normalized timestamps, ownership and permissions for repeated packaging."""
    payload = Path(payload)
    if kind not in ('zip', 'tar.gz') or payload.is_symlink() or not payload.is_dir():
        raise ValueError('Expected a staging directory and zip or tar.gz')
    archive = payload.parent / (payload.name + '.' + kind)
    files = []
    modes = set(executables)
    for path in sorted(payload.rglob('*')):
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ValueError(f'Refusing links or special files in {path}')
        if path.is_file():
            rel = path.relative_to(payload).as_posix()
            files.append((path, payload.name + '/' + rel, 0o755 if rel in modes else 0o644))
    if not files:
        raise ValueError('Refusing to archive an empty payload')
    epoch = max(315532800, int(os.environ.get('SOURCE_DATE_EPOCH', '315532800')))
    if kind == 'zip':
        stamp = datetime.fromtimestamp(epoch, timezone.utc).timetuple()[:6]
        with zipfile.ZipFile(archive, 'x') as stream:
            for path, name, mode in files:
                entry = zipfile.ZipInfo(name, stamp)
                entry.create_system = 3
                entry.external_attr = (stat.S_IFREG | mode) << 16
                entry.compress_type = zipfile.ZIP_DEFLATED
                with path.open('rb') as src, stream.open(entry, 'w') as dst:
                    shutil.copyfileobj(src, dst)
    else:
        with archive.open('xb') as raw, gzip.GzipFile(filename='', fileobj=raw, mode='wb', mtime=epoch) as gz:
            with tarfile.open(fileobj=gz, mode='w') as stream:
                for path, name, mode in files:
                    entry = tarfile.TarInfo(name)
                    entry.mode, entry.mtime, entry.size = mode, epoch, path.stat().st_size
                    with path.open('rb') as src:
                        stream.addfile(entry, src)
    return archive
