"""Focused unit tests for scripts/check_tool_catalog.py."""
from __future__ import annotations

from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parents[1] / "scripts"
CATALOG_SCRIPT = SCRIPTS_DIR / "check_tool_catalog.py"
if CATALOG_SCRIPT.is_file():
    sys.path.insert(0, str(SCRIPTS_DIR))
    import check_tool_catalog as catalog
else:
    catalog = None


def _write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


@unittest.skipUnless(
    CATALOG_SCRIPT.is_file(),
    "Local-only check_tool_catalog.py is absent in public checkouts",
)
class ToolCatalogTests(unittest.TestCase):
    def _build_fixture(self, root: Path, *, repo_skill: str | None = None, installed_skill: str | None = None) -> tuple[Path, Path]:
        programs = root / "dev"
        skills = root / "shared-skills"
        _write(
            programs / "tools-shutterpane" / "TOOL_CATALOG.md",
            "# Catalog\n\n| Repository | Entry point | Use | Installed skill |\n"
            "| --- | --- | --- | --- |\n"
            "| tools-shutterpane | `bin/screen.cmd` | Screen tool | `$demo-tool` |\n"
            "| tools-demo | `bin/demo.cmd` | Demo tool | `$demo-tool` |\n"
            "| assistant-demo | `package.json` | Non-tools prefix | `$assistant-demo` |\n",
        )
        _write(programs / "tools-shutterpane" / "bin" / "screen.cmd", "@echo ok\n")
        _write(programs / "tools-demo" / "bin" / "demo.cmd", "@echo ok\n")
        _write(programs / "assistant-demo" / "package.json", "{}\n")
        _write(
            skills / "demo-tool" / "SKILL.md",
            installed_skill
            if installed_skill is not None
            else "---\nname: demo-tool\ndescription: Personal local skill.\n---\n\nPath: C:/Users/marin/agent-files/trash\n",
        )
        _write(
            skills / "assistant-demo" / "SKILL.md",
            "---\nname: assistant-demo\ndescription: Assistant demo.\n---\n\nBody.\n",
        )
        if repo_skill is not None:
            _write(programs / "tools-demo" / "skills" / "demo-tool" / "SKILL.md", repo_skill)
        return programs, skills

    def test_accepts_compatible_portable_repo_and_personal_skill(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            programs, skills = self._build_fixture(
                Path(td),
                repo_skill="---\nname: demo-tool\ndescription: Portable skill.\n---\n\nUse <checkout>/bin/demo.cmd.\n",
            )
            result = catalog.check_catalog(programs, skills)
            self.assertEqual(result["errors"], [])
            self.assertEqual(result["warnings"], ["Portable/personal skill divergence (checked compatible): demo-tool"])

    def test_rejects_missing_installed_skill_and_bad_frontmatter(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            programs, skills = self._build_fixture(
                Path(td),
                installed_skill="---\nname: wrong-name\ndescription: Bad.\n---\n\nBody.\n",
            )
            (skills / "assistant-demo" / "SKILL.md").unlink()
            result = catalog.check_catalog(programs, skills)
            self.assertTrue(any("Installed skill identifier mismatch: demo-tool" in e for e in result["errors"]))
            self.assertTrue(any("Installed skill missing: assistant-demo" in e for e in result["errors"]))

    def test_rejects_missing_entry_point_and_private_leak_in_portable_skill(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            programs, skills = self._build_fixture(
                Path(td),
                repo_skill="---\nname: demo-tool\ndescription: Portable.\n---\n\nUse <checkout> and C:/Users/marin/agent-files/trash.\n",
            )
            (programs / "tools-demo" / "bin" / "demo.cmd").unlink()
            result = catalog.check_catalog(programs, skills)
            self.assertTrue(any("Entry point missing: tools-demo/bin/demo.cmd" in e for e in result["errors"]))
            self.assertTrue(any("Portable repo skill leaks private path" in e for e in result["errors"]))


if __name__ == "__main__":
    unittest.main()
