import { expect, test } from "bun:test";
import { a1Probe } from "./workflow";
import { QaError } from "../framework/page";

/* REQ-060: missing required release metadata fails QA instead of skipping it. */
test("the workflow probe fails when release metadata is absent", async () => {
  await expect(a1Probe({
    pageOk: async () => ({ workflow: { states: [{ id: "released" }] } }),
    expect: (ok, message) => { if (!ok) throw new QaError(message); },
  }, "/project")).rejects.toThrow(QaError);
});

/* REQ-060: a real workflow with release metadata proceeds to browser assertions. */
test("the workflow probe accepts release metadata", async () => {
  await a1Probe({
    pageOk: async () => ({ workflow: { states: [{ id: "released", release: true }] } }),
    expect: (ok, message) => { if (!ok) throw new QaError(message); },
  }, "/project");
});
