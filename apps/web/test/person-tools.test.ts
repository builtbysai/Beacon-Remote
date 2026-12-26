import assert from "node:assert/strict";
import { test } from "node:test";
import { personTools } from "@beacon-remote/protocol";
import { allTools, withheldText } from "../src/PersonTools.js";

test("the list of people says what each one may not use", () => {
  assert.equal(withheldText(null), "");
  assert.equal(withheldText([...allTools]), "");
  assert.equal(withheldText([]), "screen only, no tools");
  assert.equal(
    withheldText(
      allTools.filter((tool) => tool !== "files" && tool !== "ui_tree"),
    ),
    "without file transfer, screen structure",
  );
});

test("every tool chosen is no limit, and nothing chosen is a limit", () => {
  assert.equal(personTools([...allTools].reverse()), null);
  assert.deepEqual(personTools([]), []);
  assert.deepEqual(personTools(["print", "files", "print"]), [
    "files",
    "print",
  ]);
  assert.equal(personTools(undefined), null);
});
