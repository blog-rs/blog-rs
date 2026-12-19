"""Measure authored application code. Run from the repository root."""

import pathlib
import re
import sys

import tree_sitter
import tree_sitter_javascript as js
import tree_sitter_rust as rust
import tree_sitter_typescript as ts

RUST = tree_sitter.Parser(tree_sitter.Language(rust.language()))
TS = tree_sitter.Parser(tree_sitter.Language(ts.language_typescript()))
TSX = tree_sitter.Parser(tree_sitter.Language(ts.language_tsx()))
JS = tree_sitter.Parser(tree_sitter.Language(js.language()))
FUNCTIONS = {
    "function_item",
    "closure_expression",
    "arrow_function",
    "function_declaration",
    "function_expression",
    "generator_function",
    "generator_function_declaration",
    "method_definition",
}
BRANCHES = {
    "if_expression",
    "while_expression",
    "for_expression",
    "loop_expression",
    "if_statement",
    "while_statement",
    "for_statement",
    "for_in_statement",
    "do_statement",
    "ternary_expression",
    "switch_case",
    "catch_clause",
}
GROUPS = {
    "backend": ["backend/src"],
    "frontend": ["frontend/src", "frontend/public"],
    "gateway": ["frontend/gateway/src"],
}
SUFFIXES = {
    ".ts",
    ".tsx",
    ".js",
    ".mjs",
    ".cjs",
    ".jsx",
    ".vue",
    ".astro",
    ".rs",
    ".css",
}
GENERATED = pathlib.Path("frontend/src/lib/api/schema.gen.ts")


def decision(node):
    """Count the decisions introduced by this syntax node."""
    if node.type == "let_chain":
        return sum(c.type == "&&" for c in node.children)
    if node.type == "match_arm":
        pattern = node.child_by_field_name("pattern")
        return int(pattern.text != b"_") + int(
            pattern.child_by_field_name("condition") is not None
        )
    if node.type in ("binary_expression", "augmented_assignment_expression"):
        return int(
            any(
                c.type in {"&&", "||", "??", "&&=", "||=", "??="}
                for c in node.children
            )
        )
    return int(node.type in BRANCHES)


def visit(node, offset, scores):
    """Score nested functions separately and return only the enclosing cost."""
    inner = sum(visit(c, offset, scores) for c in node.named_children)
    total = inner + decision(node)
    if node.type not in FUNCTIONS:
        return total
    name = node.child_by_field_name("name")
    scores.append(
        (
            1 + total,
            offset + node.start_point[0] + 1,
            name.text.decode() if name else node.type,
        )
    )
    return 0


def blocks(path, code):
    """Yield parsers, executable source blocks and original line offsets."""
    if path.suffix == ".css":
        return
    if path.suffix not in (".vue", ".astro"):
        parser = {
            ".rs": RUST,
            ".tsx": TSX,
            ".jsx": JS,
            ".js": JS,
            ".mjs": JS,
            ".cjs": JS,
        }.get(path.suffix, TS)
        yield parser, code, 0
        return
    start = 0
    if path.suffix == ".astro" and code.startswith("---"):
        end = code.find("\n---", 3)
        if end < 0:
            raise ValueError(f"{path}: unclosed Astro frontmatter")
        yield TS, code[3:end], 0
        start = end + 4
    scripts = re.compile(
        r"<!--.*?-->|<script\b([^>]*)>(.*?)</script\s*>", re.S | re.I
    )
    for block in scripts.finditer(code, start):
        if block[1] is None or re.search(
            r'type=["\']application/(ld\+)?json', block[1]
        ):
            continue
        yield TSX if "tsx" in block[1] else TS, block[2], code.count(
            "\n", 0, block.start(2)
        )


def measure(path):
    """Return physical line count and per-function scores for one file."""
    if path.is_symlink():
        raise ValueError(f"{path}: symlinks are not source files")
    code = path.read_text(encoding="utf8")
    scores = []
    for parser, source, offset in blocks(path, code):
        tree = parser.parse(source.encode())
        if tree.root_node.has_error:
            raise ValueError(f"{path}:{offset+1}: could not parse source")
        module = visit(tree.root_node, offset, scores)
        if module:
            scores.append((1 + module, offset + 1, "module"))
    return (
        code.count("\n") + int(bool(code) and not code.endswith("\n")),
        scores,
    )


def check(group, roots):
    """Report every violation in one component and return whether any failed."""
    issues = [
        f"{root}: missing source directory"
        for root in roots
        if not pathlib.Path(root).is_dir()
    ]
    sizes, scores = [], []
    for path in sorted(
        p
        for root in roots
        for p in pathlib.Path(root).rglob("*")
        if p.suffix in SUFFIXES and p != GENERATED and p.is_file()
    ):
        try:
            size, functions = measure(path)
        except ValueError as error:
            issues.append(str(error))
            continue
        sizes.append(size)
        if size > 500:
            issues.append(f"{path}: {size} lines > 500")
        for value, line, name in functions:
            scores.append(value)
            if value > 10:
                issues.append(f"{path}:{line}: {name} complexity {value} > 10")
    for data, label, limit in [
        (sizes, "lines", 200),
        (scores, "complexity", 4),
    ]:
        if not data:
            issues.append(f"{group}: no {label} measured")
            continue
        mean = sum(data) / len(data)
        print(
            f"{group} {label}: n={len(data)}, mean={mean:.3f}, max={max(data)}"
        )
        if sum(data) > limit * len(data):
            issues.append(f"{group}: mean {label} > {limit}")
    for message in issues:
        print(message)
    return bool(issues)


def main():
    """Check every component without short-circuiting after a failure."""
    failed = False
    for group, roots in GROUPS.items():
        failed |= check(group, roots)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
