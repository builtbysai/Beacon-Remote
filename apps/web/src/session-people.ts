// What the viewer shows about everyone on one computer (ADR 0076). The server decides; this only words it.
export type Person = {
  id: string;
  name: string;
  owner: boolean;
  you: boolean;
  mayControl: boolean;
  connected: boolean;
  driving: boolean;
  asking: boolean;
};
export type People = { mayManage: boolean; people: Person[] };
export type Step = {
  label: string;
  path: "driver" | "driver/ask" | "people/remove";
  person: string;
};

/** This page's own connection: by its id, or the owner's unattended one, which the page knows only as the owner's. */
export function ownConnection(
  { people }: People,
  connection?: string,
): Person | undefined {
  return connection
    ? people.find((person) => person.id === connection)
    : people.find((person) => person.you && person.owner);
}

export function driverLine(people: Person[], own?: Person): string {
  const driver = people.find((person) => person.driving);
  if (!driver) return "Nobody has the mouse and keyboard";
  return driver.id === own?.id
    ? "You have the mouse and keyboard"
    : `${driver.name} has the mouse and keyboard`;
}

/** What this person may do about one row of the list. */
export function steps(view: People, person: Person, own?: Person): Step[] {
  const list: Step[] = [];
  const driver = view.people.find((one) => one.driving);
  const mine = person.id === own?.id;
  if (!person.driving && person.mayControl && person.connected) {
    if (view.mayManage || (driver && driver.id === own?.id))
      list.push({
        label: mine ? "Take control" : "Give control",
        path: "driver",
        person: person.id,
      });
    else if (mine)
      list.push(
        driver
          ? { label: "Ask for control", path: "driver/ask", person: person.id }
          : { label: "Take control", path: "driver", person: person.id },
      );
  }
  if (view.mayManage && !mine)
    list.push({ label: "Remove", path: "people/remove", person: person.id });
  return list;
}
