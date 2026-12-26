#!/usr/bin/env python3
"""Write Pawket's iPhone shortcut: Share, Pawket, Video or Song, saved.

It asks the computer over the phone link (docs/API.md, "The phone link"), so
nothing but Pawket and Apple's Shortcuts app is involved.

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


IS, HAS_NO_VALUE, DOES_NOT_CONTAIN = 4, 101, 999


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
    # The import question fills this in: http://my-mac.local:3988/#k=…
    code = s.add("gettext", WFTextActionText="")
    _, end = s.when(code, DOES_NOT_CONTAIN, "/#k=")
    s.say("Edit this shortcut and paste your code in the first box. It’s on the Pawket page you opened with your phone.")
    end()
    parts = s.add("text.split", text=attach(code), WFTextSeparator="Custom", WFTextCustomSeparator="/#k=")
    home = s.add("getitemfromlist", WFInput=attach(parts), WFItemSpecifier="First Item")
    key = s.add("getitemfromlist", WFInput=attach(parts), WFItemSpecifier="Last Item")

    choose, end = s.block("choosefrommenu", WFMenuPrompt="Save this as", WFMenuItems=["Video", "Song"])
    choose(WFMenuItemTitle="Video")
    s.add("gettext", WFTextActionText="video")
    choose(WFMenuItemTitle="Song")
    s.add("gettext", WFTextActionText="song")
    want = end()

    headers = fields(X_Pawket_Token=key)
    shared = {"Type": "ExtensionInput", "Aggrandizements": [
        {"Type": "WFCoercionVariableAggrandizement", "CoercionItemClass": "WFStringContentItem"}]}
    answer = s.add("downloadurl", WFURL=text(home, "/v1/share"), WFHTTPMethod="POST", ShowHeaders=True,
                   WFHTTPHeaders=headers, WFHTTPBodyType="JSON", WFJSONValues=fields(url=shared, want=want))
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
    s.add("savetocameraroll", WFInput=attach(file))
    s.add("notification", WFNotificationActionTitle="Pawket", WFNotificationActionBody="Saved to Photos.", WFNotificationActionSound=False)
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
        "WFWorkflowImportQuestions": [{
            "ActionIndex": 0, "Category": "Parameter", "ParameterKey": "WFTextActionText", "DefaultValue": "",
            "Text": "Paste your code from the Pawket page",
        }],
    }


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with open(sys.argv[1], "wb") as out:
        plistlib.dump(pawket(), out, fmt=plistlib.FMT_BINARY)
