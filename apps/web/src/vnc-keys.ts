/** The keysym of a character, as X11 numbers them; for what a phone's keyboard types. */
export function keysym(character: string): number {
  const code = character.codePointAt(0)!;
  if (character === "\n" || character === "\r") return 0xff0d;
  if (character === "\t") return 0xff09;
  // Latin-1 is its own number; everything else says that it is Unicode.
  return (code >= 0x20 && code <= 0x7e) || (code >= 0xa0 && code <= 0xff)
    ? code
    : 0x01000000 | code;
}
export const BACKSPACE = 0xff08;
