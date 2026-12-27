"""Portable tests for native reachability: directory."""
import copy
import unittest
import macos_directory_rows as directory_rows
import macos_directory_arrows as directory_arrows
import macos_directory_navigation as directory_navigation
import macos_aggregate_navigation as aggregate_navigation


class DirectoryRowsTests(unittest.TestCase):
    def receipt(self, percent):
        height = 48 * percent // 100
        outer = [100, 100, 700, 420]
        inner = [110, 142, 680, 266]
        labels = {ident: [f"small-{i:03}；文件"] for i, ident in enumerate(directory_rows.ROWS)}
        state = dict(window=[0, 0, 980, 640], outer=outer, inner=inner,
                     selection=["键盘已选择：其他小项"], labels=labels,
                     rows={ident: [110, 142+i*(height+4), 660, height]
                           for i, ident in enumerate(directory_rows.ROWS)})
        steps = []
        before = state
        for key, ident in directory_rows.SEQUENCE:
            after = copy.deepcopy(before)
            if ident in directory_rows.ROWS:
                row = after["rows"][ident]
                dy = (inner[1]-row[1] if row[1] < inner[1] else
                      min(0, inner[1]+inner[3]-row[1]-row[3]))
                for r in after["rows"].values():
                    r[1] += dy
            steps.append(dict(key=key, id=ident, observed=ident, candidates=[ident], state=after,
                delta=directory_rows.transition(before, after, ident, key)))
            before = after
        return dict(requested_text_scale=percent, directory_entry_reachability=dict(pid=7),
                    directory_rows_reachability=dict(status="passed", pid=7,
                        text_scale_percent=percent, focus=steps))

    def test_inner_scroll_roundtrip_both_scales(self):
        for percent in (100, 200):
            self.assertTrue(directory_rows.directory_rows_probe_passed(self.receipt(percent)))

    def test_reject_changed_focus_selection_clipping_and_fabricated_scroll(self):
        for mutate in (
            lambda p: p["focus"].pop(),
            lambda p: p["focus"][5].update(candidates=["usage-keyboard"]),
            lambda p: p["focus"][5]["state"].update(selection=["键盘未选择"]),
            lambda p: p["focus"][5]["state"]["rows"]["usage-row-0-1"].__setitem__(1, 700),
            lambda p: p["focus"][5]["delta"].update(inner_delta=30),
            lambda p: p["focus"][5]["state"]["inner"].__setitem__(1, 500),
        ):
            child = self.receipt(200)
            mutate(child["directory_rows_reachability"])
            self.assertFalse(directory_rows.directory_rows_probe_passed(child))


class DirectoryArrowsTests(unittest.TestCase):
    def receipt(self, percent):
        height = 48 * percent // 100
        stride = height + 4
        outer = [100, 100, 700, 420]
        initial = dict(window=[0, 0, 980, 640], outer=outer, inner=[110, 570, 680, 266],
                       page=0, rows=[[110, 570+i*stride, 660, height] for i in range(20)],
                       labels=[[f"small-{i:03}；文件"] for i in range(20)],
                       selection=["键盘已选择：其他小项"])
        before = initial
        steps = []
        scroll = 0
        for key, index in directory_arrows.SEQUENCE:
            after = copy.deepcopy(before)
            if index is not None:
                page, slot = divmod(index, 20)
                inner = [110, 254, 680, 266]
                top = slot*stride-scroll
                if top < 0:
                    scroll = slot*stride
                elif top+height > 266:
                    scroll = slot*stride+height-266
                after.update(page=page, inner=inner,
                    rows=[[110, inner[1]+i*stride-scroll, 660, height] for i in range(20)],
                    labels=[[f"small-{page*20+i:03}；文件"] for i in range(20)],
                    selection=[f"键盘已选择：small-{index:03}"])
            steps.append(dict(key=key, index=index, focus=directory_arrows.BROWSER,
                candidates=[directory_arrows.BROWSER], state=after,
                delta=directory_arrows.movement(before, after, key, index)))
            before = after
        return dict(requested_text_scale=percent, directory_rows_reachability=dict(pid=7),
                    directory_arrows_reachability=dict(pid=7, status="passed",
                        text_scale_percent=percent, steps=steps))

    def test_cross_page_and_reverse_at_both_scales(self):
        for percent in (100, 200):
            self.assertTrue(directory_arrows.directory_arrows_probe_passed(self.receipt(percent)))

    def test_reject_wrong_focus_page_identity_selection_or_displacement(self):
        for mutate in (
            lambda p: p["steps"].pop(),
            lambda p: p["steps"][21].update(focus="usage-row-1-0"),
            lambda p: p["steps"][21]["state"].update(page=0),
            lambda p: p["steps"][21]["state"]["labels"][0].__setitem__(0, "small-000；文件"),
            lambda p: p["steps"][21]["state"].update(selection=["键盘已选择：small-019"]),
            lambda p: p["steps"][21]["delta"].update(inner_delta=0),
            lambda p: p["steps"][21]["state"]["rows"][0].__setitem__(1, 950),
            lambda p: p["steps"][1]["delta"].update(outer_delta=0),
        ):
            child = self.receipt(200)
            mutate(child["directory_arrows_reachability"])
            self.assertFalse(directory_arrows.directory_arrows_probe_passed(child))


class DirectoryNavigationTests(unittest.TestCase):
    @staticmethod
    def receipt(percent):
        root = "返回目录 fixture"
        steps = []
        before = None
        for key, path, selected in directory_navigation.SEQUENCE:
            # Native geometry model: arrows reveal list, directory switches
            # return to the header. The real helper must supply these bounds.
            summary = path == directory_navigation.SUMMARY_PATH
            y = -150 if key == "down" and not summary else 115
            height = 45*percent/100
            def control(bounds, label, enabled=True):
                return dict(bounds=bounds, labels=[label], enabled=enabled)
            s = dict(window=[0, 0, 980, 640], outer=[100, 100, 800, 500],
                inner=[115, 310 if key == "down" and not summary else 680, 760, 266],
                anchor=[115, y, 760, height+24],
                back=control([115, y, 100, height], "返回上级", bool(path)),
                selection=control([115, y+height, 300, 24],
                    "键盘未选择" if selected is None else f"键盘已选择：{selected}"),
                summary=summary, row_ids=[] if summary else ["usage-row-0-0"],
                row=None if summary else control(
                    [115, 310 if key == "down" else 680, 750, 48*percent/100],
                    directory_navigation.FIRST_ROWS[path]+" · 8 KiB · 100%"),
                second=control([115, 310+48*percent/100, 750, 48*percent/100],
                    directory_navigation.SECOND_ROW+" · 4 KiB") if path == ("project",)
                    and key == "down" else None,
                crumbs=[control([225+i*100, y, 95, height], label, i<len(path))
                    for i, label in enumerate([root]+[f"返回目录 {name}" for name in path])])
            steps.append(dict(key=key, path=list(path), selected=selected,
                focus=directory_navigation.BROWSER, candidates=[directory_navigation.BROWSER],
                state=s, delta=directory_navigation.movement(before or s, s, key)))
            before = s
        return dict(requested_text_scale=percent, directory_arrows_reachability=dict(pid=7),
            directory_navigation_reachability=dict(pid=7, status="passed",
                text_scale_percent=percent, steps=steps))

    def test_nested_navigation_and_return_at_both_scales(self):
        for percent in (100, 200):
            self.assertTrue(directory_navigation.directory_navigation_probe_passed(self.receipt(percent)))

    def test_clipped_header_transition_requires_next_real_row(self):
        for percent in (100, 200):
            child = self.receipt(percent)
            steps = child["directory_navigation_reachability"]["steps"]
            steps[9]["state"]["row"] = None  # Normal Enter reveals header; list is below viewport.
            self.assertTrue(directory_navigation.directory_navigation_probe_passed(child))
            steps[10]["state"]["row"] = None  # Down must reveal the actual ordinary file row.
            self.assertFalse(directory_navigation.directory_navigation_probe_passed(child))

    def test_missing_visible_row_or_wrong_breadcrumb_rejected(self):
        child = self.receipt(100)
        steps = child["directory_navigation_reachability"]["steps"]
        steps[9]["state"]["row"] = None
        steps[9]["state"]["inner"][1] = 550  # List intersects the outer viewport.
        self.assertFalse(directory_navigation.directory_navigation_probe_passed(child))
        steps[9]["state"]["inner"][1] = 680
        steps[9]["state"]["crumbs"][2]["labels"] = ["返回目录 wrong"]
        self.assertFalse(directory_navigation.directory_navigation_probe_passed(child))

    def test_reject_incomplete_or_false_navigation_evidence(self):
        for mutate in (
            lambda p: p["steps"].pop(),
            lambda p: p.update(pid=8),
            lambda p: p["steps"][2].update(focus="usage-back"),
            lambda p: p["steps"][2]["state"]["crumbs"][1].update(labels=["返回目录 other"]),
            lambda p: p["steps"][4]["state"]["crumbs"][2].update(enabled=True),
            lambda p: p["steps"][6]["state"]["selection"].update(labels=["键盘已选择：target"]),
            lambda p: p["steps"][2]["state"]["anchor"].__setitem__(1, -100),
            lambda p: p["steps"][4].update(delta=0),
            lambda p: p["steps"][10]["state"]["row"].update(labels=["other；文件；8 KiB"]),
            lambda p: p["steps"][7]["state"]["inner"].__setitem__(1, 700),
            lambda p: p["steps"][13]["state"]["back"].update(enabled=True),
            lambda p: p["steps"][4]["state"].update(summary=False),
            lambda p: p["steps"][5]["state"].update(row=copy.deepcopy(p["steps"][3]["state"]["row"])),
            lambda p: p["steps"][5]["state"]["selection"].update(labels=["键盘已选择：artifact.bin"]),
            lambda p: p["steps"][5]["state"]["row_ids"].append("usage-row-0-2"),
            lambda p: p["steps"][5]["state"]["inner"].__setitem__(1, 660),
            lambda p: p["steps"][8]["state"]["second"].update(labels=["wrong；目录 · 4 KiB"]),
        ):
            child = self.receipt(200)
            mutate(child["directory_navigation_reachability"])
            self.assertFalse(directory_navigation.directory_navigation_probe_passed(child))


class AggregateNavigationTests(unittest.TestCase):
    @staticmethod
    def receipt(percent):
        steps = []
        before = None
        for key, expanded, selected, slot in aggregate_navigation.SEQUENCE:
            y = -150 if slot is not None else 115
            h = 45*percent/100
            row_y = 310 if slot is not None else 680
            row_h = 48*percent/100
            def control(bounds, label, enabled=True):
                return dict(bounds=bounds, labels=[label], enabled=enabled)
            names = ["small-000；文件", "small-001；文件"] if expanded else [
                "project；目录", "其他小项；聚合项"]
            s = dict(window=[0, 0, 980, 640], outer=[100, 100, 800, 500],
                inner=[115, row_y, 760, 266], anchor=[115, y, 760, h+24],
                back=control([115, y, 100, h], "返回上级", expanded),
                crumb=control([225, y, 95, h], "返回目录 fixture", False),
                selection=control([115, y+h, 300, 24],
                    "键盘未选择" if selected is None else f"键盘已选择：{selected}"),
                rows=[control([115, row_y+i*row_h, 750, row_h], name+" · 8 KiB")
                    for i, name in enumerate(names)],
                close=control([115, y+h+40, 200, h], "返回目录列表") if expanded else None)
            steps.append(dict(key=key, expanded=expanded, selected=selected, slot=slot,
                focus=aggregate_navigation.BROWSER, candidates=[aggregate_navigation.BROWSER],
                state=s, delta=aggregate_navigation.movement(before or s, s, key)))
            before = s
        return dict(requested_text_scale=percent, directory_navigation_reachability=dict(pid=7),
            aggregate_navigation_reachability=dict(pid=7, status="passed",
                text_scale_percent=percent, steps=steps))

    def test_both_keyboard_exit_routes_and_root_noop(self):
        for percent in (100, 200):
            self.assertTrue(aggregate_navigation.aggregate_navigation_probe_passed(self.receipt(percent)))

    def test_reject_wrong_aggregate_identity_or_geometry(self):
        for mutate in (
            lambda p: p["steps"].pop(),
            lambda p: p.update(pid=8),
            lambda p: p["steps"][3].update(focus="usage-close-group"),
            lambda p: p["steps"][3]["state"].update(close=None),
            lambda p: p["steps"][4]["state"]["rows"][0].update(labels=["small-002；文件 · 8 KiB"]),
            lambda p: p["steps"][5]["state"]["crumb"].update(labels=["返回目录 child"]),
            lambda p: p["steps"][8]["state"]["back"].update(enabled=False),
            lambda p: p["steps"][10].update(delta=0),
            lambda p: p["steps"][11]["state"]["inner"].__setitem__(1, 700),
            lambda p: p["steps"][5]["state"]["selection"].update(labels=["键盘已选择：其他小项"]),
        ):
            child = self.receipt(200)
            mutate(child["aggregate_navigation_reachability"])
            self.assertFalse(aggregate_navigation.aggregate_navigation_probe_passed(child))
