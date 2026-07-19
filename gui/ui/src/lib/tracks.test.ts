import { routePath } from "./tracks";
import { expect, test } from "vitest";
const R = (x: number, y: number, w = 100, h = 180) => ({ left: x, top: y, right: x + w, bottom: y + h, width: w, height: h } as DOMRect);
const stage = R(0, 0, 900, 700);

test("down route starts at source bottom-center and ends at target top-center", () => {
  const d = routePath(R(100, 50), R(120, 400), "down", stage);
  expect(d.startsWith("M 150 230")).toBe(true); // src bottom-center (100+50, 50+180)
  expect(d.trim().endsWith("170 400")).toBe(true); // tgt top-center (120+50, 400)
});
test("leftReturn elbows around a left channel", () => {
  const d = routePath(R(300, 500), R(400, 50), "leftReturn", stage);
  expect(d).toMatch(/^M 300 590 C /); // starts at source left-center
});
