import assert from "node:assert/strict";
import { test } from "node:test";
import {
  favouritesFirst,
  inChoice,
  matchesSearch,
  parseTags,
  tagsInUse,
} from "../src/address-book.js";

const desk = {
  name: "Front desk",
  group: "Office",
  tags: ["Till", "Windows 11"],
  note: "Ask Ana before restarting",
  favourite: false,
};
const laptop = { name: "Laptop", group: null, tags: ["till"], favourite: true };

test("tags are read from a comma list, once each", () => {
  assert.deepEqual(parseTags(" Till, windows   11,, till ,"), [
    "Till",
    "windows 11",
  ]);
  assert.deepEqual(parseTags(""), []);
});

test("search looks in names, groups, tags and notes, word by word", () => {
  assert.ok(matchesSearch(desk, "ana office"));
  assert.ok(matchesSearch(desk, " WINDOWS "));
  assert.ok(matchesSearch(laptop, ""));
  assert.equal(matchesSearch(desk, "ana laptop"), false);
  // One word cannot match across two fields.
  assert.equal(matchesSearch(desk, "deskoffice"), false);
});

test("a group and a tag of the same name are different choices", () => {
  assert.ok(inChoice(desk, "group:Office"));
  assert.equal(inChoice(desk, "tag:Office"), false);
  assert.ok(inChoice(laptop, "tag:Till"));
  assert.ok(inChoice(laptop, ""));
  assert.deepEqual(tagsInUse([desk, laptop]), ["Till", "Windows 11"]);
});

test("favourites come first and the rest keep their order", () => {
  assert.deepEqual(
    favouritesFirst([desk, { name: "Attic" }, laptop]).map((e) => e.name),
    ["Laptop", "Front desk", "Attic"],
  );
});
