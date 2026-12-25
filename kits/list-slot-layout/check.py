"""Check command list and queue method positions against the two candidate layouts.

python -B check.py                          check the layout table and the classifier
python -B check.py --sxng-root ../SXNG      also classify the adapter tables of a product checkout
python -B check.py --calls calls.json       write the synthetic caller of each layout
"""

import argparse
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

LAYOUTS = json.loads(Path(__file__).with_name("layouts.json").read_text(encoding="utf-8"))
INTERFACES = ("list", "queue")
SOURCES = {
    "list": "Engine/compat/d3d12-xs/src/command_list.rs",
    "queue": "Engine/compat/d3d12-xs/src/queue.rs",
}
ASSIGNMENT = re.compile(r"slots\[([^\]]+)\]\s*=\s*(.+?)\s+as\s+\*const\s*\(\);")
NAMED_SLOT = re.compile(r"(?:[a-zA-Z_]\w*::)*[a-zA-Z_]\w*")


def slots(interface, layout):
    """Method name by slot for layout 1 or 2."""
    table = LAYOUTS[interface]
    out = {}
    for entry in table["methods"]:
        slot = entry["slots"][layout - 1]
        if slot is not None:
            out[slot] = entry["method"]
    if layout == 2:
        for entry in table["inserted"]:
            out[entry["slot"]] = entry["method"]
    return out


def adapter_methods(interface):
    """Layout method by adapter function name."""
    return {name: entry["method"] for entry in LAYOUTS[interface]["methods"] for name in entry["adapter"]}


def parse_adapter(text, source=None):
    """Slot to function name from the `static VTABLE` block of an adapter source."""
    start = text.index("static VTABLE")
    end = text.index("Vtable(slots)", start)
    assigned = {}
    for expression, name in ASSIGNMENT.findall(text[start:end]):
        expression = expression.strip()
        if expression.isdecimal():
            slot = int(expression)
        else:
            if source is None or NAMED_SLOT.fullmatch(expression) is None:
                raise ValueError(f"Unresolved slot index: {expression}")
            *modules, constant = expression.split("::")
            code = text
            if modules:
                module = source.with_suffix("").joinpath(*modules).with_suffix(".rs")
                code = module.read_text(encoding="utf-8")
            value = re.search(rf"\bconst\s+{re.escape(constant)}\s*:\s*usize\s*=\s*(\d+)\s*;", code)
            if value is None:
                raise ValueError(f"Unresolved slot index: {expression}")
            slot = int(value[1])
        if slot in assigned:
            raise ValueError(f"Duplicate slot assignment: {slot}")
        assigned[slot] = name
    return assigned


def classify(interface, table):
    """Which layouts each assigned slot agrees with, and the verdict for the table."""
    names = adapter_methods(interface)
    by_layout = {layout: slots(interface, layout) for layout in (1, 2)}
    rows, unmapped = [], []
    for slot, function in sorted(table.items()):
        method = names.get(function)
        if method is None:
            unmapped.append((slot, function))
            continue
        agrees = tuple(layout for layout in (1, 2) if by_layout[layout].get(slot) == method)
        rows.append((slot, method, agrees))
    deciding = {agrees for _, _, agrees in rows if len(agrees) == 1}
    if not deciding:
        verdict = "undetermined"
    elif len(deciding) == 2:
        verdict = "mixed"
    else:
        verdict = f"layout {next(iter(deciding))[0]}"
    if any(not agrees for _, _, agrees in rows):
        verdict += ", misplaced"
    return verdict, rows, unmapped


def call(interface, layout, table):
    """Run the synthetic caller of a layout through an adapter table.

    Each method that the adapter implements, and each method that layout 2
    inserts, is called at its slot. The outcome is `intended`, `unsupported`
    or the method the call reaches instead.
    """
    names = adapter_methods(interface)
    tracked = set(names.values())
    inserted = {entry["method"] for entry in LAYOUTS[interface]["inserted"]}
    outcomes = {}
    for slot, method in sorted(slots(interface, layout).items()):
        if method not in tracked and method not in inserted:
            continue
        function = table.get(slot)
        if function is None:
            outcome = "unsupported"
        else:
            reached = names.get(function, function)
            outcome = "intended" if reached == method else f"reaches {reached}"
        outcomes[method] = (slot, outcome)
    return outcomes


def caller_script(interface, layout):
    """The calls a synthetic guest of a layout makes, with byte offsets and shapes."""
    shapes = {entry["method"]: entry.get("shape") for entry in LAYOUTS[interface]["methods"]}
    shapes.update({entry["method"]: entry["shape"] for entry in LAYOUTS[interface]["inserted"]})
    insertion = LAYOUTS[interface]["insertion"]
    return [{"method": method, "slot": slot, "offset": f"0x{8 * slot:x}", "shape": shapes.get(method)}
            for slot, method in sorted(slots(interface, layout).items()) if slot >= insertion]


def layout_table(interface, layout):
    """An adapter table that follows one layout exactly, for every mapped method."""
    names = {entry["method"]: entry["adapter"][0] for entry in LAYOUTS[interface]["methods"] if entry["adapter"]}
    return {slot: names[method] for slot, method in slots(interface, layout).items() if method in names}


def mixed_list_table():
    """Indirect execution at its layout 1 slot, the later list methods at their layout 2 slots."""
    table = {slot: f for slot, f in layout_table("list", 2).items() if f != "indirect::execute"}
    table[59] = "indirect::execute"
    return table


class LayoutTable(unittest.TestCase):
    def test_layouts_follow_the_insertion_rule(self):
        for interface in INTERFACES:
            table = LAYOUTS[interface]
            insertion = table["insertion"]
            for entry in table["methods"]:
                first, second = entry["slots"]
                with self.subTest(interface=interface, method=entry["method"]):
                    if first is not None:
                        self.assertEqual(second, first + 2 if first >= insertion else first)
            inserted = [entry["slot"] for entry in table["inserted"]]
            self.assertEqual(inserted, [insertion, insertion + 1])

    def test_slots_are_unique(self):
        for interface in INTERFACES:
            for layout in (1, 2):
                with self.subTest(interface=interface, layout=layout):
                    entries = [e["slots"][layout - 1] for e in LAYOUTS[interface]["methods"]]
                    if layout == 2:
                        entries += [e["slot"] for e in LAYOUTS[interface]["inserted"]]
                    entries = [slot for slot in entries if slot is not None]
                    self.assertEqual(len(entries), len(set(entries)))

    def test_adapter_names_are_unique(self):
        for interface in INTERFACES:
            names = [name for entry in LAYOUTS[interface]["methods"] for name in entry["adapter"]]
            self.assertEqual(len(names), len(set(names)))


class Classifier(unittest.TestCase):
    def test_exact_layouts_are_recognised(self):
        for interface in INTERFACES:
            for layout in (1, 2):
                with self.subTest(interface=interface, layout=layout):
                    verdict, _, unmapped = classify(interface, layout_table(interface, layout))
                    self.assertEqual(verdict, f"layout {layout}")
                    self.assertEqual(unmapped, [])

    def test_a_table_of_unshifted_methods_is_undetermined(self):
        table = {slot: f for slot, f in layout_table("list", 1).items() if slot < 59}
        self.assertEqual(classify("list", table)[0], "undetermined")

    def test_mixed_and_misplaced_tables_are_reported(self):
        self.assertEqual(classify("list", mixed_list_table())[0], "mixed")
        table = dict(layout_table("queue", 2))
        table[20] = table.pop(16)
        self.assertEqual(classify("queue", table)[0], "layout 2, misplaced")

    def test_unknown_functions_are_listed(self):
        _, _, unmapped = classify("queue", {0: "query", 9: "something_new"})
        self.assertEqual(unmapped, [(9, "something_new")])


class SyntheticCaller(unittest.TestCase):
    def test_a_matching_table_serves_every_call(self):
        for interface in INTERFACES:
            for layout in (1, 2):
                with self.subTest(interface=interface, layout=layout):
                    outcomes = call(interface, layout, layout_table(interface, layout))
                    inserted = {entry["method"] for entry in LAYOUTS[interface]["inserted"]}
                    for method, (_, outcome) in outcomes.items():
                        self.assertEqual(outcome, "unsupported" if method in inserted else "intended")

    def test_the_mixed_list_table_fails_both_callers(self):
        table = mixed_list_table()
        first = call("list", 1, table)
        second = call("list", 2, table)
        self.assertEqual(first["ExecuteIndirect"], (59, "intended"))
        self.assertEqual(first["pipeline wait"], (130, "unsupported"))
        self.assertEqual(first["extended reset"], (137, "unsupported"))
        self.assertEqual(second["ExecuteIndirect"], (61, "unsupported"))
        self.assertEqual(second["inserted marker 1"], (59, "reaches ExecuteIndirect"))
        self.assertEqual(second["pipeline cache action"], (131, "intended"))
        self.assertEqual(second["extended reset"], (139, "intended"))

    def test_caller_script_lists_offsets_from_the_insertion(self):
        script = caller_script("list", 2)
        self.assertEqual(script[0], {"method": "inserted marker 1", "slot": 59, "offset": "0x1d8", "shape": "unknown"})
        indirect = next(item for item in script if item["method"] == "ExecuteIndirect")
        self.assertEqual(indirect["offset"], "0x1e8")
        queue = {item["method"]: item["offset"] for item in caller_script("queue", 1)}
        self.assertEqual((queue["Signal"], queue["present"]), ("0x70", "0xf0"))

    def test_parser_reads_the_vtable_block(self):
        text = ("fn other() { slots[3] = nothing as *const (); }\n"
                "static VTABLE: Vtable<38> = {\n    let mut slots = x;\n"
                "    slots[0] = query as *const ();\n"
                "    slots[37] = set_root_constant::<37, false> as *const ();\n"
                "    Vtable(slots)\n};\n")
        self.assertEqual(parse_adapter(text), {0: "query", 37: "set_root_constant::<37, false>"})

    def test_parser_reports_indirect_execution_at_a_named_index(self):
        source_text = ("static VTABLE: Vtable<160> = {\n"
                       "    slots[indirect::EXECUTE_SLOT] = indirect::execute as *const ();\n"
                       "    Vtable(slots)\n};\n")
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "command_list.rs"
            module = source.with_suffix("")
            module.mkdir()
            (module / "indirect.rs").write_text("pub(super) const EXECUTE_SLOT: usize = 61;\n",
                                                encoding="utf-8")
            self.assertEqual(call("list", 2, parse_adapter(source_text, source))["ExecuteIndirect"],
                             (61, "intended"))
            with self.assertRaisesRegex(ValueError, "Unresolved slot index"):
                parse_adapter(source_text.replace("EXECUTE_SLOT", "UNKNOWN_SLOT"), source)


def report(root, expected_layout):
    """Print the classification and both callers for the adapter tables under `root`."""
    matches = True
    for interface in INTERFACES:
        source = root / SOURCES[interface]
        table = parse_adapter(source.read_text(encoding="utf-8"), source)
        verdict, rows, unmapped = classify(interface, table)
        print(f"{interface}: {len(table)} slots, {verdict}")
        if expected_layout is not None and verdict != f"layout {expected_layout}":
            print(f"{interface}: expected layout {expected_layout}", file=sys.stderr)
            matches = False
        insertion = LAYOUTS[interface]["insertion"]
        for slot, method, agrees in rows:
            if slot >= insertion:
                which = " and ".join(map(str, agrees)) or "neither"
                print(f"  slot {slot} {method}: layout {which}")
        for slot, function in unmapped:
            print(f"  slot {slot} {function}: not in the layout table")
        for layout in (1, 2):
            outcomes = call(interface, layout, table)
            failed = {m: o for m, o in outcomes.items() if o[1] != "intended"}
            print(f"  layout {layout} caller: {len(outcomes) - len(failed)} intended"
                  + "".join(f"; {m} at {s}: {o}" for m, (s, o) in failed.items()))
            if layout == expected_layout:
                missing = set(failed).intersection(adapter_methods(interface).values())
                if missing:
                    print(f"{interface}: missing required methods: {', '.join(sorted(missing))}",
                          file=sys.stderr)
                    matches = False
    return matches


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sxng-root", type=Path, help="product checkout whose adapter tables are classified")
    parser.add_argument("--expect-layout", type=int, choices=(1, 2), help="required adapter layout in both tables")
    parser.add_argument("--calls", type=Path, help="write the synthetic caller of each layout as JSON")
    args, rest = parser.parse_known_args()
    if args.expect_layout is not None and args.sxng_root is None:
        parser.error("--expect-layout requires --sxng-root")
    result = unittest.main(argv=[sys.argv[0], "-v", *rest], exit=False).result
    if not result.wasSuccessful():
        return 1
    if args.calls:
        script = {interface: {f"layout {layout}": caller_script(interface, layout) for layout in (1, 2)}
                  for interface in INTERFACES}
        args.calls.write_text(json.dumps(script, indent=1) + "\n", encoding="utf-8")
        print(f"caller written to {args.calls}")
    if args.sxng_root and not report(args.sxng_root, args.expect_layout):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
