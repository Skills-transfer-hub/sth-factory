import json
from pathlib import Path
import tarfile
import tempfile
import unittest
import zipfile

from bundle import archive_tree, sha256, supplemental_notices
from export_source import MANIFEST, ROOT, stage
from package_cli import package


class Releases(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.bins = self.temp / 'bin'
        self.bins.mkdir()
        self.metadata = {'packages': [], 'resolve': {'nodes': []}}
        for name in ['sth-dsh', 'sth-factory']:
            for suffix in ('', '.exe'):
                (self.bins / (name + suffix)).write_bytes(b'fixture')

    def test_build_inventory_matches_and_archives_are_repeatable(self):
        for target in ['aarch64-apple-darwin', 'x86_64-pc-windows-gnu', 'x86_64-unknown-linux-gnu']:
            with self.subTest(target=target):
                out = self.temp / target
                a = package(ROOT, self.bins, out, target, self.metadata)
                b = package(ROOT, self.bins, self.temp / (target + '-repeat'), target, self.metadata)
                self.assertEqual(a.read_bytes(), b.read_bytes())
                manifest = next(out.rglob('BUILD.json'))
                build = json.loads(manifest.read_bytes())
                self.assertEqual(build['components_sha256'], sha256(manifest.parent / 'COMPONENTS.json'))
                self.assertEqual(build['target'], target)
                self.assertEqual(len(build['binaries_sha256']), 2)
                for name, digest in build['binaries_sha256'].items():
                    self.assertEqual(sha256(manifest.parent / name), digest)
                self.assertEqual((out / 'SHA256SUMS').read_text().split()[0], sha256(a))
                if 'linux' in target:
                    with tarfile.open(a) as stream:
                        binary = next(p for p in stream if p.name.endswith('/sth-factory'))
                        self.assertEqual(binary.mode, 0o755)
                        self.assertEqual((binary.uid, binary.gid), (0, 0))
                else:
                    with zipfile.ZipFile(a) as stream:
                        if 'windows-gnu' in target:
                            self.assertTrue(any(p.endswith('/COPYING.GCC.RUNTIME') for p in stream.namelist()))
                        else:
                            binary = next(p for p in stream.infolist() if p.filename.endswith('/sth-factory'))
                            self.assertEqual((binary.external_attr >> 16) & 0o777, 0o755)
                with self.assertRaises(ValueError):
                    package(ROOT, self.bins, out, target, self.metadata)

    def test_missing_binary_is_an_error(self):
        (self.bins / 'sth-dsh').unlink()
        out = self.temp / 'missing'
        with self.assertRaises(ValueError):
            package(ROOT, self.bins, out, 'aarch64-apple-darwin', self.metadata)
        self.assertFalse(out.exists())

    def test_no_unreviewed_files_or_symlinks(self):
        src = self.temp / 'src'
        listing = src / MANIFEST
        listing.parent.mkdir(parents=True)
        listing.write_text('file\n')
        (src / 'file').write_text('ok')
        (src / '.env').write_text('outside')
        stage(src, self.temp / 'copy')
        self.assertFalse((self.temp / 'copy/.env').exists())
        for name in ('.env', '.git/config', '../file', '/absolute', 'folder/../file', 'C:\\path'):
            listing.write_text(name + '\n')
            with self.assertRaises(ValueError):
                stage(src, self.temp / 'bad')
        listing.write_text('linked\n')
        try:
            (src / 'linked').symlink_to(src / 'file')
        except OSError:
            self.skipTest('Creating symlinks requires a system permission')
        with self.assertRaises(ValueError):
            stage(src, self.temp / 'bad')
        with self.assertRaises(ValueError):
            archive_tree(src, 'zip')

    def test_manifest_covers_runtime_sources_and_is_self_contained(self):
        copy = self.temp / 'factory'
        count = stage(ROOT, copy)
        self.assertEqual(count, stage(copy, self.temp / 'second'))
        self.assertFalse((copy / '.git').exists())
        for path in (ROOT / 'crates').rglob('*'):
            if path.is_file() and not path.name.startswith('.'):
                self.assertEqual(path.read_bytes(), (copy / path.relative_to(ROOT)).read_bytes())
        self.assertTrue(supplemental_notices())


if __name__ == '__main__':
    unittest.main()
