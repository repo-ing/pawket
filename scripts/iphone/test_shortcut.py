#!/usr/bin/env python3
"""Run the shortcut's steps against a stand-in for the computer.

    python3 scripts/iphone/test_shortcut.py

A small reader of the shortcut file does what Apple's app does with each
action, as far as Pawket uses them. An action it doesn't know is an error.
"""
import json
import re
import unittest

from make_shortcut import KEPT, SLOT, pawket

CODE = "http://my-mac.local:3988/#k=0123456789abcdef0123456789abcdef"
KEY = CODE.split("=")[1]


class Exit(Exception):
    pass


class Phone:
    """`computer(method, url, headers, body)` answers with JSON or bytes.

    `kept` is the code from last time, `agrees` the answer to a question.
    """

    def __init__(self, computer, choice="Video", shared="https://example.com/clip", kept=CODE, agrees=True, wait=lambda: None):
        self.shortcut, self.computer = pawket(), computer
        self.choice, self.shared, self.kept, self.agrees, self.wait = choice, shared, kept, agrees, wait
        self.said, self.asked, self.photos, self.files, self.out, self.variables = [], [], [], [], {}, {}

    def get(self, value):
        """A parameter with its references filled in."""
        if not isinstance(value, dict):
            return value
        kind = value.get("WFSerializationType")
        if kind == "WFTextTokenAttachment":
            return self.reference(value["Value"])
        if kind == "WFTextTokenString":
            string, places = value["Value"]["string"], value["Value"]["attachmentsByRange"]
            assert string.count(SLOT) == len(places)
            units = string.encode("utf-16-le")
            for place in sorted(places, key=lambda place: -int(re.findall(r"\d+", place)[0])):
                at = int(re.findall(r"\d+", place)[0]) * 2
                assert units[at:at + 2].decode("utf-16-le") == SLOT, place
                units = units[:at] + str(self.reference(places[place])).encode("utf-16-le") + units[at + 2:]
            return units.decode("utf-16-le")
        if kind == "WFDictionaryFieldValue":
            return {self.get(item["WFKey"]): self.get(item["WFValue"]) for item in value["Value"]["WFDictionaryFieldValueItems"]}
        if value.get("Type") == "Variable":
            return self.get(value["Variable"])
        raise AssertionError(value)

    def reference(self, value):
        if value["Type"] == "Variable":
            return self.variables[value["VariableName"]]
        return self.shared if value["Type"] == "ExtensionInput" else self.out[value["OutputUUID"]]

    def run(self):
        try:
            self.steps(self.shortcut["WFWorkflowActions"])
        except Exit:
            pass
        return self

    def steps(self, actions):
        at, last = 0, None
        while at < len(actions):
            name = actions[at]["WFWorkflowActionIdentifier"].removeprefix("is.workflow.actions.")
            p = actions[at]["WFWorkflowActionParameters"]
            if p.get("WFControlFlowMode") == 0:
                group = p["GroupingIdentifier"]
                marks = [i for i in range(at, len(actions)) if actions[i]["WFWorkflowActionParameters"].get("GroupingIdentifier") == group]
                bodies = {i: actions[i + 1:j] for i, j in zip(marks, marks[1:])}
                if name == "conditional":
                    left, right = self.get(p["WFInput"]), self.get(p.get("WFConditionalActionString"))
                    holds = {4: left == right, 5: left != right, 99: right is not None and right in str(left),
                             100: left is not None, 101: left is None}[p["WFCondition"]]
                    if holds:
                        last = self.steps(bodies[at])
                    elif len(marks) == 3:
                        last = self.steps(bodies[marks[1]])
                elif name == "repeat.count":
                    for _ in range(p["WFRepeatCount"]):
                        self.steps(bodies[at])
                elif name == "choosefrommenu":
                    titles = {actions[i]["WFWorkflowActionParameters"]["WFMenuItemTitle"]: i for i in marks[1:-1]}
                    assert list(titles) == p["WFMenuItems"]
                    last = self.steps(bodies[titles[self.choice]])
                else:
                    raise AssertionError(name)
                at = marks[-1]
                p = actions[at]["WFWorkflowActionParameters"]
            else:
                last = getattr(self, name.replace(".", "_"))(p)
            self.out[p["UUID"]] = last
            at += 1
        return last

    def gettext(self, p): return self.get(p["WFTextActionText"])
    def text_split(self, p): return self.get(p["text"]).split({"New Lines": "\n"}.get(p["WFTextSeparator"]) or p["WFTextCustomSeparator"])
    def setvariable(self, p): self.variables[p["WFVariableName"]] = self.get(p["WFInput"])
    def detect_text(self, p): return self.get(p["WFInput"])
    def getitemfromlist(self, p): return self.get(p["WFInput"])[{"First Item": 0, "Last Item": -1}[p["WFItemSpecifier"]]]
    def delay(self, p): self.wait()
    def exit(self, p): raise Exit

    def alert(self, p):
        if not p["WFAlertActionCancelButtonShown"]:
            self.said.append(self.get(p["WFAlertActionMessage"]))
            return
        self.asked.append(self.get(p["WFAlertActionMessage"]))
        if not self.agrees:
            raise Exit

    def documentpicker_open(self, p):
        assert (p["WFGetFilePath"], p["WFShowFilePicker"], p["WFFileErrorIfNotFound"]) == (KEPT, False, False)
        return self.kept

    def documentpicker_save(self, p):
        if p["WFAskWhereToSave"]:
            self.files.append(self.get(p["WFInput"]))
            return
        assert (p["WFFileDestinationPath"], p["WFSaveFileOverwrite"]) == (KEPT, True)
        self.kept = self.get(p["WFInput"])

    def notification(self, p): self.said.append(self.get(p["WFNotificationActionBody"]))
    def savetocameraroll(self, p): self.photos.append(self.get(p["WFInput"]))

    def getvalueforkey(self, p):
        value = self.get(p["WFInput"])
        for key in self.get(p["WFDictionaryKey"]).split("."):
            value = value.get(key) if isinstance(value, dict) else None
        return value

    def downloadurl(self, p):
        body = self.get(p["WFJSONValues"]) if p["WFHTTPMethod"] == "POST" else None
        return self.computer(p["WFHTTPMethod"], self.get(p["WFURL"]), self.get(p.get("WFHTTPHeaders", {}) or None) or {}, body)


class Computer:
    home = "http://my-mac.local:3988"

    def __init__(self, kind="video", looks=3, end=None, refuse=None):
        self.kind, self.looks, self.end, self.refuse, self.asked = kind, looks, end, refuse, []

    def __call__(self, method, url, headers, body):
        assert url.startswith(f"{self.home}/v1/"), url
        path = url.removeprefix(self.home)
        self.asked.append((method, path, body))
        if path.startswith("/v1/files/"):
            return b"the file"
        assert headers == {"X-Pawket-Token": KEY}, headers
        if method == "POST":
            return self.refuse or {"id": "j1", "title": "Clip"}
        assert path == "/v1/share/j1"
        self.looks -= 1
        if self.looks > 0:
            return {"state": "working"}
        return self.end or {"state": "done", "kind": self.kind, "url": "/v1/files/j1?ticket=t", "filename": "clip"}


class Tests(unittest.TestCase):
    def test_a_video_goes_to_photos(self):
        computer = Computer()
        phone = Phone(computer, shared="Look https://example.com/clip").run()
        self.assertEqual(computer.asked[0], ("POST", "/v1/share", {"url": "Look https://example.com/clip", "want": "video"}))
        self.assertEqual((phone.photos, phone.files, phone.said), ([b"the file"], [], ["Saved to Photos."]))
        self.assertEqual(computer.asked[-1][1], "/v1/files/j1?ticket=t")

    def test_a_song_goes_to_files(self):
        computer = Computer(kind="audio")
        phone = Phone(computer, choice="Song").run()
        self.assertEqual(computer.asked[0][2]["want"], "song")
        self.assertEqual((phone.photos, phone.files, phone.said), ([], [b"the file"], []))

    def test_says_why_it_cannot_start(self):
        phone = Phone(Computer(refuse={"error": {"code": "pairing_required", "message": "Scan the code again."}})).run()
        self.assertEqual(phone.said, ["Scan the code again."])

    def test_says_why_a_save_failed(self):
        phone = Phone(Computer(end={"state": "failed", "message": "That video is private."})).run()
        self.assertEqual((phone.said, phone.photos), (["That video is private."], []))

    def test_the_page_connects_it(self):
        computer = Computer()
        phone = Phone(computer, shared=CODE, kept=None).run()
        self.assertEqual((phone.kept, phone.said, phone.asked, computer.asked), (CODE, ["Pawket is connected."], [], []))

    def test_the_page_puts_a_video_in_photos(self):
        for kept in (None, CODE, CODE + "\n"):
            computer = Computer()
            phone = Phone(computer, shared=f"{CODE}\n/v1/files/j1?ticket=t", kept=kept).run()
            self.assertEqual((phone.photos, phone.said, phone.asked), ([b"the file"], ["Saved to Photos."], []))
            self.assertEqual((phone.kept, computer.asked), (CODE, [("GET", "/v1/files/j1?ticket=t", None)]))

    def test_another_computer_needs_a_yes(self):
        other = CODE.replace("my-mac", "other")
        for agrees, kept in ((True, other), (False, CODE)):
            phone = Phone(Computer(), shared=other, agrees=agrees).run()
            self.assertEqual((phone.asked, phone.kept), (["http://other.local:3988"], kept))

    def test_a_piece_of_the_code_is_not_the_code(self):
        for shared in (CODE[:-1], "http:\n/#k=\n/v1/files/\n//example.com/clip.mp4"):
            computer = Computer()
            phone = Phone(computer, shared=shared, agrees=False).run()
            self.assertEqual((len(phone.asked), phone.kept, computer.asked, phone.photos), (1, CODE, [], []))

    def test_asks_to_connect_first(self):
        computer = Computer()
        phone = Phone(computer, kept=None).run()
        self.assertEqual((len(phone.said), computer.asked), (1, []))

    def test_gives_up_in_the_end(self):
        phone = Phone(Computer(looks=10**9)).run()
        self.assertIn("very long", phone.said[0])

    def test_every_reference_points_back(self):
        seen = set()
        for action in pawket()["WFWorkflowActions"]:
            parameters = action["WFWorkflowActionParameters"]
            for used in re.findall(r'"OutputUUID": "([^"]+)"', json.dumps(parameters)):
                self.assertIn(used, seen)
            self.assertNotIn(parameters["UUID"], seen)
            seen.add(parameters["UUID"])


if __name__ == "__main__":
    unittest.main()
