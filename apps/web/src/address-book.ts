/** Finding computers among many: favourites, groups, tags and notes, all kept with the account. None grants access. */
export type Entry = {
  name: string;
  group?: string | null;
  tags?: string[];
  note?: string | null;
  favourite?: boolean;
};

/** Tags as typed, separated by commas: spaces trimmed, and the same tag in other letter case kept once. */
export function parseTags(typed: string): string[] {
  const seen = new Set<string>();
  return typed
    .split(",")
    .map((tag) => tag.trim().replace(/\s+/g, " "))
    .filter((tag) => {
      const key = tag.toLowerCase();
      if (!tag || seen.has(key)) return false;
      seen.add(key);
      return true;
    });
}

/** Every word of the search is somewhere in the name, group, tags or note. */
export function matchesSearch(entry: Entry, search: string): boolean {
  const text = [entry.name, entry.group, ...(entry.tags ?? []), entry.note]
    .filter(Boolean)
    .join("\n")
    .toLowerCase();
  return search
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.includes(word));
}

/** The chosen group ("group:Office") or tag ("tag:laptop"); an empty choice is every computer. */
export function inChoice(entry: Entry, choice: string): boolean {
  if (!choice) return true;
  const [kind, value] = [
    choice.slice(0, choice.indexOf(":")),
    choice.slice(choice.indexOf(":") + 1),
  ];
  return kind === "group"
    ? entry.group === value
    : (entry.tags ?? []).some(
        (tag) => tag.toLowerCase() === value.toLowerCase(),
      );
}

/** The tags in use, once each whatever their letter case, in order. */
export function tagsInUse(entries: Entry[]): string[] {
  return parseTags(entries.flatMap((entry) => entry.tags ?? []).join(",")).sort(
    (a, b) => a.localeCompare(b),
  );
}

/** Favourites first; otherwise the list keeps its own order. */
export function favouritesFirst<T extends Entry>(list: T[]): T[] {
  return [
    ...list.filter((entry) => entry.favourite),
    ...list.filter((entry) => !entry.favourite),
  ];
}
