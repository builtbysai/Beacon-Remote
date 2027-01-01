import assert from "node:assert/strict";
import test from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { ForgotForm, SignupForm } from "../src/AccountEntry.js";

const onSignIn = () => {};

test("a server without sign-up says accounts come by invitation instead of showing a form that can only fail", () => {
  const closed = renderToStaticMarkup(
    createElement(SignupForm, { onSignIn, closed: true }),
  );
  assert.match(closed, /Accounts are by invitation/);
  assert.doesNotMatch(closed, /<form/);
  const open = renderToStaticMarkup(createElement(SignupForm, { onSignIn }));
  assert.match(open, /<form/);
});

test("a server that cannot send email says so on the reset page", () => {
  const closed = renderToStaticMarkup(
    createElement(ForgotForm, { onSignIn, closed: true }),
  );
  assert.match(closed, /can’t send email/);
  assert.doesNotMatch(closed, /<form/);
  assert.match(
    renderToStaticMarkup(createElement(ForgotForm, { onSignIn })),
    /<form/,
  );
});
