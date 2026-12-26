#!/usr/bin/env python3
"""Write Pawket's iPhone shortcut: Share, Pawket, Video or Song, saved.

It asks the computer over the phone link (docs/API.md, "The phone link"), so
nothing but Pawket and Apple's Shortcuts app is involved.

It is the same for everyone and asks for nothing when it is added. Pawket's
page starts it with this phone's code, and a file to put in Photos if there is
one, each on its own line:

    http://my-mac.local:3988/#k=0123…
    /v1/files/…

It keeps the code in its own folder, for the Share button.

    python3 scripts/iphone/make_shortcut.py Pawket.shortcut

iPhones only add signed shortcuts. Signing needs a Mac signed in to iCloud:

    shortcuts sign --mode anyone --input Pawket.shortcut --output signed/Pawket.shortcut
"""
import plistlib
import sys
import uuid

SLOT = "\ufffc"
PATIENCE = 1800  # looks, about a second apart


class Shortcut:
    def __init__(self):
        self.actions = []

    def add(self, name, **parameters):
        """One action. Returns a reference to what it puts out."""
        me = str(uuid.uuid5(uuid.NAMESPACE_URL, f"pawket-shortcut-{len(self.actions)}")).upper()
        self.actions.append({
            "WFWorkflowActionIdentifier": f"is.workflow.actions.{name}",
            "WFWorkflowActionParameters": {"UUID": me, **parameters},
        })
        return {"Type": "ActionOutput", "OutputUUID": me, "OutputName": name}

    def block(self, name, **parameters):
        """A block of actions; `middle` and `end` belong to it."""
        group = str(uuid.uuid5(uuid.NAMESPACE_URL, f"pawket-block-{len(self.actions)}")).upper()
        self.add(name, GroupingIdentifier=group, WFControlFlowMode=0, **parameters)
        middle = lambda **more: self.add(name, GroupingIdentifier=group, WFControlFlowMode=1, **more)
        end = lambda: self.add(name, GroupingIdentifier=group, WFControlFlowMode=2)
        return middle, end

    def when(self, subject, code, text=None):
        test = {"WFInput": {"Type": "Variable", "Variable": attach(subject)}, "WFCondition": code}
        if text is not None:
            test["WFConditionalActionString"] = text
        return self.block("conditional", **test)

    def value(self, key, of):
        return self.add("getvalueforkey", WFDictionaryKey=key, WFInput=attach(of))

    def say(self, message):
        self.add("alert", WFAlertActionTitle="Pawket", WFAlertActionMessage=message, WFAlertActionCancelButtonShown=False)
        self.add("exit")

    def tell(self, message):
        self.add("notification", WFNotificationActionTitle="Pawket", WFNotificationActionBody=message, WFNotificationActionSound=False)

    def photos(self, file):
        self.add("savetocameraroll", WFInput=attach(file))
        self.tell("Saved to Photos.")

    def keep(self, reference):
        self.add("setvariable", WFVariableName="code", WFInput=attach(reference))

    def lines(self, of, separator):
        """The first and the last part of a text."""
        how = {"WFTextSeparator": "New Lines"} if separator == "\n" else {
            "WFTextSeparator": "Custom", "WFTextCustomSeparator": separator}
        parts = self.add("text.split", text=attach(of), **how)
        return [self.add("getitemfromlist", WFInput=attach(parts), WFItemSpecifier=which) for which in ("First Item", "Last Item")]


IS, IS_NOT, CONTAINS, HAS_VALUE, HAS_NO_VALUE = 4, 5, 99, 100, 101
CODE = "/#k="
FILE = "\n/v1/files/"
KEPT = "Pawket.txt"


def attach(reference):
    return {"WFSerializationType": "WFTextTokenAttachment", "Value": reference}


def text(*parts):
    """Words and references in one text."""
    string, places = "", {}
    for part in parts:
        if isinstance(part, str):
            string += part
        else:
            places["{%d, 1}" % (len(string.encode("utf-16-le")) // 2)] = part
            string += SLOT
    return {"WFSerializationType": "WFTextTokenString", "Value": {"string": string, "attachmentsByRange": places}}


def fields(**items):
    return {"WFSerializationType": "WFDictionaryFieldValue", "Value": {"WFDictionaryFieldValueItems": [
        {"WFItemType": 0, "WFKey": text(key.replace("_", "-")), "WFValue": text(value)} for key, value in items.items()
    ]}}


def pawket():
    s = Shortcut()
    shared = {"Type": "ExtensionInput", "Aggrandizements": [
        {"Type": "WFCoercionVariableAggrandizement", "CoercionItemClass": "WFStringContentItem"}]}
    given = s.add("gettext", WFTextActionText=text(shared))
    kept = s.add("detect.text", WFInput=attach(s.add(
        "documentpicker.open", WFShowFilePicker=False, WFGetFilePath=KEPT, WFFileErrorIfNotFound=False)))
    s.keep(kept)

    otherwise, end = s.when(given, CONTAINS, CODE)
    new, wanted = s.lines(given, "\n")
    # Any web page can start a shortcut, so all but the very same code needs a yes.
    _, end_known = s.when(kept, HAS_VALUE)
    _, end_other = s.when(s.lines(kept, "\n")[0], IS_NOT, text(new))
    s.add("alert", WFAlertActionTitle="Use Pawket on another computer?", WFAlertActionMessage=text(s.lines(new, CODE)[0]),
          WFAlertActionCancelButtonShown=True)
    end_other()
    end_known()
    s.keep(new)
    otherwise()
    _, end_known = s.when(kept, HAS_NO_VALUE)
    s.say("Open the Pawket page on this phone and tap Connect.")
    end_known()
    end()
    code = {"Type": "Variable", "VariableName": "code"}
    home, key = s.lines(code, CODE)

    _, end = s.when(given, CONTAINS, FILE)
    s.photos(s.add("downloadurl", WFURL=text(home, wanted), WFHTTPMethod="GET"))
    end()
    s.add("documentpicker.save", WFInput=attach(s.add("gettext", WFTextActionText=text(code))), WFAskWhereToSave=False,
          WFFileDestinationPath=KEPT, WFSaveFileOverwrite=True)
    _, end = s.when(given, CONTAINS, FILE)
    s.add("exit")
    end()
    _, end = s.when(given, CONTAINS, CODE)
    s.tell("Pawket is connected.")
    s.add("exit")
    end()

    choose, end = s.block("choosefrommenu", WFMenuPrompt="Save this as", WFMenuItems=["Video", "Song"])
    choose(WFMenuItemTitle="Video")
    s.add("gettext", WFTextActionText="video")
    choose(WFMenuItemTitle="Song")
    s.add("gettext", WFTextActionText="song")
    want = end()

    headers = fields(X_Pawket_Token=key)
    answer = s.add("downloadurl", WFURL=text(home, "/v1/share"), WFHTTPMethod="POST", ShowHeaders=True,
                   WFHTTPHeaders=headers, WFHTTPBodyType="JSON", WFJSONValues=fields(url=given, want=want))
    job = s.value("id", answer)
    _, end = s.when(job, HAS_NO_VALUE)
    s.say(text(s.value("error.message", answer)))
    end()

    _, end_repeat = s.block("repeat.count", WFRepeatCount=PATIENCE)
    now = s.add("downloadurl", WFURL=text(home, "/v1/share/", job), WFHTTPMethod="GET", ShowHeaders=True, WFHTTPHeaders=headers)
    state = s.value("state", now)
    _, end = s.when(state, IS, "done")
    file = s.add("downloadurl", WFURL=text(home, s.value("url", now)), WFHTTPMethod="GET")
    otherwise, end_kind = s.when(s.value("kind", now), IS, "audio")
    # Shortcuts can't add songs to the Music app.
    s.add("documentpicker.save", WFInput=attach(file), WFAskWhereToSave=True)
    otherwise()
    s.photos(file)
    end_kind()
    s.add("exit")
    end()
    _, end = s.when(state, IS, "failed")
    s.say(text(s.value("message", now)))
    end()
    s.add("delay", WFDelayTime=1)
    end_repeat()
    s.say("This is taking very long. Look at Pawket on your computer.")

    return {
        "WFWorkflowActions": s.actions,
        "WFWorkflowClientVersion": "4033.0.4.3",
        "WFWorkflowMinimumClientVersion": 900,
        "WFWorkflowMinimumClientVersionString": "900",
        "WFWorkflowIcon": {"WFWorkflowIconStartColor": 255, "WFWorkflowIconGlyphNumber": 61440},
        "WFWorkflowTypes": ["ActionExtension"],
        "WFQuickActionSurfaces": [],
        "WFWorkflowInputContentItemClasses": ["WFURLContentItem", "WFStringContentItem"],
        "WFWorkflowOutputContentItemClasses": [],
        "WFWorkflowHasShortcutInputVariables": True,
        "WFWorkflowHasOutputFallback": False,
        # Started from the Home Screen, it takes the link you copied.
        "WFWorkflowNoInputBehavior": {"Name": "WFWorkflowNoInputBehaviorGetClipboard", "Parameters": {}},
        "WFWorkflowImportQuestions": [],
    }


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with open(sys.argv[1], "wb") as out:
        plistlib.dump(pawket(), out, fmt=plistlib.FMT_BINARY)
