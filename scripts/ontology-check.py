#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = [
#   "rdflib>=7.0",
#   "pyshacl>=0.26",
#   "jsonschema>=4.21",
#   "referencing>=0.35",
# ]
# ///
"""Validate bilterm's ontology/ directory (agent groups plan, phase OG0).

Usage:
    uv run scripts/ontology-check.py [--ontology DIR] [--normative DIR]
                                     [--ontologic BIN --logic-lib DIR]

Checks (one line each, then PASS n/n or FAIL k/n):
  ttl-parse      every *.ttl under the ontology dir parses
  labels         every bilterm class/property has rdfs:label and skos:definition
  declared       every bilterm: IRI used anywhere is declared in bilterm_domain.ttl,
                 every tax: IRI used is declared in the taxonomy
  schemas        every ontology/schemas/*.schema.json is a valid 2020-12 schema
  examples-json  examples/*.example.json validate against grouping-session.schema.json
                 (files named bad-* must FAIL)
  jsonld         the good JSON example plus context.jsonld parses as JSON-LD and uses
                 only declared bilterm: terms
  shacl          shapes/*.shacl.ttl against examples/*.ttl (good conforms; bad-* must
                 fail with every expected violation)
  rooting        every bilterm class reaches BFO entity (BFO_0000001) via
                 rdfs:subClassOf, and every bfo:/cco: term used is declared, using
                 the normative tier 1/2 files given by --normative (skipped without it)
  logic          bilterm_domain.logic has balanced parentheses; with --ontologic BIN,
                 also runs `BIN -i FILE -t lint --lib-path DIR`

Not wired into scripts/verify.sh (owner decision 7 in
docs/plans/agent-groups-and-ontology.md).
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

from rdflib import Graph, Namespace, URIRef
from rdflib.namespace import OWL, RDF, RDFS, SKOS

BILTERM = "https://w3id.org/bilterm/onto#"
TAX = "https://w3id.org/bilterm/onto/taxonomy#"
BFO = "http://purl.obolibrary.org/obo/BFO_"
CCO = "http://www.ontologyrepository.com/CommonCoreOntologies/"
BFO_ENTITY = URIRef(BFO + "0000001")

# Violations the bad SHACL example must produce (substring of the shape message).
EXPECTED_BAD_SHACL = [
    "exactly one lead",
    "acyclic",
    "at least one member",
    "pane key MUST be",
    "MUST NOT contain",
]

RESULTS: list[tuple[str, bool, str]] = []


def record(name: str, ok: bool, detail: str = "") -> None:
    RESULTS.append((name, ok, detail))
    status = "ok  " if ok else "FAIL"
    print(f"{status} {name}{': ' + detail if detail else ''}")


def skip(name: str, detail: str) -> None:
    print(f"skip {name}: {detail}")


def parse_ttl(path: Path) -> Graph:
    g = Graph()
    g.parse(path, format="turtle")
    return g


def iris_in(g: Graph, prefix: str) -> set[URIRef]:
    out: set[URIRef] = set()
    for triple in g:
        for term in triple:
            if isinstance(term, URIRef) and str(term).startswith(prefix):
                out.add(term)
    return out


def check_ttl(onto: Path) -> dict[Path, Graph]:
    graphs: dict[Path, Graph] = {}
    errors = []
    for path in sorted(onto.rglob("*.ttl")):
        try:
            graphs[path] = parse_ttl(path)
        except Exception as exc:  # noqa: BLE001 - report every parse failure
            errors.append(f"{path.relative_to(onto)}: {exc}")
    record("ttl-parse", not errors, "; ".join(errors) or f"{len(graphs)} files")
    return graphs


def check_labels(domain: Graph) -> None:
    missing = []
    kinds = (OWL.Class, OWL.ObjectProperty, OWL.DatatypeProperty, OWL.AnnotationProperty)
    for kind in kinds:
        for s in domain.subjects(RDF.type, kind):
            if not str(s).startswith(BILTERM):
                continue
            if (s, RDFS.label, None) not in domain or (s, SKOS.definition, None) not in domain:
                missing.append(str(s)[len(BILTERM):])
    record("labels", not missing, ", ".join(sorted(missing)) or "all terms labelled and defined")


def declared_terms(g: Graph, prefix: str) -> set[URIRef]:
    return {s for s in g.subjects(RDF.type, None) if isinstance(s, URIRef) and str(s).startswith(prefix)}


def check_declared(graphs: dict[Path, Graph], domain: Graph, taxonomy: Graph) -> None:
    b_decl = declared_terms(domain, BILTERM)
    t_decl = declared_terms(taxonomy, TAX)
    problems = []
    for path, g in graphs.items():
        for iri in iris_in(g, BILTERM) - b_decl:
            problems.append(f"{path.name}: bilterm:{str(iri)[len(BILTERM):]}")
        for iri in iris_in(g, TAX) - t_decl:
            problems.append(f"{path.name}: tax:{str(iri)[len(TAX):]}")
    record("declared", not problems, "; ".join(sorted(problems)[:20]) or f"{len(b_decl)} bilterm + {len(t_decl)} tax terms")


def schema_registry(schema_dir: Path):
    from referencing import Registry, Resource

    schemas = {}
    for path in sorted(schema_dir.glob("*.schema.json")):
        schemas[path] = json.loads(path.read_text(encoding="utf-8"))
    resources = [(s["$id"], Resource.from_contents(s)) for s in schemas.values()]
    return schemas, Registry().with_resources(resources)


def check_schemas(onto: Path):
    from jsonschema import Draft202012Validator

    schema_dir = onto / "schemas"
    errors = []
    try:
        schemas, registry = schema_registry(schema_dir)
    except Exception as exc:  # noqa: BLE001
        record("schemas", False, f"load: {exc}")
        return None, None
    for path, schema in schemas.items():
        try:
            Draft202012Validator.check_schema(schema)
            if not schema.get("$id", "").endswith("/" + path.name):
                errors.append(f"{path.name}: $id does not end with the file name")
        except Exception as exc:  # noqa: BLE001
            errors.append(f"{path.name}: {exc}")
    record("schemas", not errors, "; ".join(errors) or f"{len(schemas)} schemas")
    return schemas, registry


def check_examples_json(onto: Path, schemas, registry) -> None:
    from jsonschema import Draft202012Validator, FormatChecker

    if schemas is None:
        record("examples-json", False, "schemas did not load")
        return
    root = next(s for p, s in schemas.items() if p.name == "grouping-session.schema.json")
    validator = Draft202012Validator(root, registry=registry, format_checker=FormatChecker())
    problems, count = [], 0
    for path in sorted((onto / "examples").glob("*.example.json")):
        count += 1
        doc = json.loads(path.read_text(encoding="utf-8"))
        errs = sorted(validator.iter_errors(doc), key=lambda e: list(e.absolute_path))
        bad = path.name.startswith("bad-")
        if bad and not errs:
            problems.append(f"{path.name}: expected schema errors, got none")
        if not bad and errs:
            problems.append(f"{path.name}: {errs[0].message} at /{'/'.join(map(str, errs[0].absolute_path))}")
        if bad and errs:
            print(f"     {path.name}: {len(errs)} expected error(s), first: {errs[0].message[:100]}")
    record("examples-json", not problems and count > 0, "; ".join(problems) or f"{count} examples")


def check_jsonld(onto: Path, domain: Graph) -> None:
    ctx = json.loads((onto / "context.jsonld").read_text(encoding="utf-8"))
    problems = []
    b_decl = declared_terms(domain, BILTERM)
    for path in sorted((onto / "examples").glob("*.example.json")):
        if path.name.startswith("bad-"):
            continue
        doc = json.loads(path.read_text(encoding="utf-8"))
        doc["@context"] = ctx["@context"]
        g = Graph()
        try:
            g.parse(data=json.dumps(doc), format="json-ld")
        except Exception as exc:  # noqa: BLE001
            problems.append(f"{path.name}: {exc}")
            continue
        if len(g) == 0:
            problems.append(f"{path.name}: no triples")
        undeclared = {p for p in g.predicates() if str(p).startswith(BILTERM)} - b_decl
        if undeclared:
            problems.append(f"{path.name}: undeclared predicates {sorted(str(u)[len(BILTERM):] for u in undeclared)}")
        else:
            print(f"     {path.name}: {len(g)} triples via context.jsonld")
    record("jsonld", not problems, "; ".join(problems))


def check_shacl(onto: Path, domain: Graph, taxonomy: Graph) -> None:
    from pyshacl import validate

    shapes = Graph()
    for path in sorted((onto / "shapes").glob("*.shacl.ttl")):
        shapes.parse(path, format="turtle")
    ont = Graph()
    for t in domain:
        ont.add(t)
    for t in taxonomy:
        ont.add(t)
    problems, count = [], 0
    for path in sorted((onto / "examples").glob("*.ttl")):
        count += 1
        data = parse_ttl(path)
        conforms, _, text = validate(
            data, shacl_graph=shapes, ont_graph=ont, inference="rdfs", advanced=True, allow_warnings=False
        )
        if path.name.startswith("bad-"):
            if conforms:
                problems.append(f"{path.name}: expected violations, conforms")
                continue
            missing = [m for m in EXPECTED_BAD_SHACL if m not in text]
            if missing:
                problems.append(f"{path.name}: missing expected violations {missing}")
            else:
                n = text.count("Constraint Violation")
                print(f"     {path.name}: fails as intended ({n} violations, all {len(EXPECTED_BAD_SHACL)} expected kinds)")
        elif not conforms:
            problems.append(f"{path.name}: does not conform:\n{text}")
        else:
            print(f"     {path.name}: conforms")
    record("shacl", not problems and count > 0, "; ".join(problems))


def check_rooting(domain: Graph, graphs: dict[Path, Graph], normative: Path | None) -> None:
    if normative is None:
        skip("rooting", "no --normative DIR (or BILTERM_ONTO_NORMATIVE) given")
        return
    tier12 = Graph()
    files = sorted(normative.glob("*.ttl"))
    for path in files:
        tier12.parse(path, format="turtle")
    if not files:
        record("rooting", False, f"no *.ttl in {normative}")
        return
    merged = Graph()
    for t in tier12:
        merged.add(t)
    for t in domain:
        merged.add(t)
    # Every bfo:/cco: IRI used in bilterm files must be declared in the normative files.
    declared = {s for s in tier12.subjects(RDF.type, None) if isinstance(s, URIRef)}
    used: set[URIRef] = set()
    for g in graphs.values():
        used |= iris_in(g, BFO) | iris_in(g, CCO)
    unknown = sorted(str(u) for u in used - declared)
    # Every bilterm class reaches BFO entity.
    unrooted = []
    classes = [c for c in domain.subjects(RDF.type, OWL.Class) if str(c).startswith(BILTERM)]
    for c in classes:
        seen, frontier = set(), [c]
        while frontier:
            node = frontier.pop()
            if node in seen:
                continue
            seen.add(node)
            frontier.extend(o for o in merged.objects(node, RDFS.subClassOf) if isinstance(o, URIRef))
        if BFO_ENTITY not in seen:
            unrooted.append(str(c)[len(BILTERM):])
    ok = not unknown and not unrooted
    detail = []
    if unknown:
        detail.append(f"undeclared tier 1/2 IRIs: {unknown}")
    if unrooted:
        detail.append(f"classes not rooted in BFO entity: {unrooted}")
    record(
        "rooting",
        ok,
        "; ".join(detail) or f"{len(classes)} classes rooted; {len(used)} tier 1/2 IRIs all declared in {len(files)} normative files",
    )


def check_logic(onto: Path, ontologic: str | None, lib: Path | None) -> None:
    path = onto / "bilterm_domain.logic"
    if not path.exists():
        skip("logic", "no bilterm_domain.logic")
        return
    depth, bad_line = 0, None
    for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        code = line.split(";", 1)[0]
        in_str = False
        for ch in code:
            if ch == '"':
                in_str = not in_str
            elif not in_str and ch == "(":
                depth += 1
            elif not in_str and ch == ")":
                depth -= 1
                if depth < 0 and bad_line is None:
                    bad_line = lineno
    if depth != 0 or bad_line:
        record("logic", False, f"unbalanced parentheses (depth {depth}, first underflow line {bad_line})")
        return
    if not ontologic:
        record("logic", True, "parentheses balanced (no --ontologic given, lint skipped)")
        return
    cmd = [ontologic, "-i", str(path), "-t", "lint"]
    if lib:
        cmd += ["--lib-path", str(lib)]
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=300, check=False)
    out = (proc.stdout + proc.stderr).strip().splitlines()
    record("logic", proc.returncode == 0, out[-1] if out else f"exit {proc.returncode}")


def main() -> int:
    here = Path(__file__).resolve().parent
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ontology", type=Path, default=here.parent / "ontology", help="ontology dir (default: repo ontology/)")
    ap.add_argument(
        "--normative",
        type=Path,
        default=Path(os.environ["BILTERM_ONTO_NORMATIVE"]) if os.environ.get("BILTERM_ONTO_NORMATIVE") else None,
        help="dir with the tier 1 (BFO 2020) and tier 2 (CCO) *.ttl files; enables the rooting check",
    )
    ap.add_argument("--ontologic", help="path to an OntoLogic binary; enables the .logic lint")
    ap.add_argument("--logic-lib", type=Path, help="OntoLogic --lib-path holding bfo_2020.logic and cco_core.logic")
    args = ap.parse_args()
    onto: Path = args.ontology

    graphs = check_ttl(onto)
    domain = graphs.get(onto / "bilterm_domain.ttl")
    taxonomy = graphs.get(onto / "bilterm_taxonomy.skos.ttl")
    if domain is None or taxonomy is None:
        record("core-files", False, "bilterm_domain.ttl or bilterm_taxonomy.skos.ttl missing or unparseable")
    else:
        check_labels(domain)
        check_declared(graphs, domain, taxonomy)
        schemas, registry = check_schemas(onto)
        check_examples_json(onto, schemas, registry)
        check_jsonld(onto, domain)
        check_shacl(onto, domain, taxonomy)
        check_rooting(domain, graphs, args.normative)
    check_logic(onto, args.ontologic, args.logic_lib)

    failed = [n for n, ok, _ in RESULTS if not ok]
    total = len(RESULTS)
    print(f"{'PASS' if not failed else 'FAIL'} {total - len(failed)}/{total}" + (f": {', '.join(failed)}" if failed else ""))
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
