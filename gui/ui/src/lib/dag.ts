import type { DepEdge, TaskNode } from "../types";
import { routePath, type Route } from "./tracks";

export type PositionedNode = TaskNode & { x: number; y: number; w: number; h: number };
export type LaidEdge = { from: string; to: string; satisfied: boolean; d: string };
export type DagLayout = { positioned: PositionedNode[]; edges: LaidEdge[]; width: number; height: number };

const COL_W = 190; // layer stride (node 150 + gap)
const ROW_H = 74; // row stride within a layer
const NODE_W = 150;
const NODE_H = 48;
const PAD = 16;

/** Longest-prereq-chain depth for each node (its layer). Pure, cycle-safe: a
 * visited set on the current DFS path bounds the walk so a (theoretically
 * impossible) cycle terminates instead of recursing forever. */
function layerOf(
  id: string,
  prereqs: Map<string, string[]>,
  memo: Map<string, number>,
  onPath: Set<string>,
): number {
  const cached = memo.get(id);
  if (cached !== undefined) return cached;
  if (onPath.has(id)) return 0; // cycle guard
  onPath.add(id);
  const ps = prereqs.get(id) ?? [];
  const depth = ps.length === 0 ? 0 : 1 + Math.max(...ps.map((p) => layerOf(p, prereqs, memo, onPath)));
  onPath.delete(id);
  memo.set(id, depth);
  return depth;
}

/** Layered DAG layout: x by dependency depth, y by order within the layer.
 * Placement only (JS) — never touches readiness/blocker STATE (that is Rust). */
export function layoutDag(nodes: TaskNode[], edges: DepEdge[]): DagLayout {
  const ids = new Set(nodes.map((n) => n.id));
  // prereqs[dependent] = [prereq...] (only edges whose BOTH ends have a node).
  const live = edges.filter((e) => ids.has(e.from) && ids.has(e.to));
  const prereqs = new Map<string, string[]>();
  for (const e of live) {
    const arr = prereqs.get(e.to) ?? [];
    arr.push(e.from);
    prereqs.set(e.to, arr);
  }
  const memo = new Map<string, number>();
  const layer = new Map<string, number>();
  for (const n of nodes) layer.set(n.id, layerOf(n.id, prereqs, memo, new Set()));

  const rowInLayer = new Map<number, number>();
  const positioned: PositionedNode[] = nodes.map((n) => {
    const l = layer.get(n.id)!;
    const row = rowInLayer.get(l) ?? 0;
    rowInLayer.set(l, row + 1);
    return { ...n, x: PAD + l * COL_W, y: PAD + row * ROW_H, w: NODE_W, h: NODE_H };
  });

  const byId = new Map(positioned.map((p) => [p.id, p]));
  const rectOf = (p: PositionedNode) => ({
    left: p.x, top: p.y, right: p.x + p.w, bottom: p.y + p.h, width: p.w, height: p.h,
  });
  const laid: LaidEdge[] = live.map((e) => {
    const a = byId.get(e.from)!;
    const b = byId.get(e.to)!;
    // prereq is left of dependent -> use the leftReturn/down routing symmetrically;
    // a horizontal cubic reads cleanly for a left->right layered DAG.
    const route: Route = b.y >= a.y ? "down" : "up";
    return { from: e.from, to: e.to, satisfied: e.satisfied, d: routePath(rectOf(a), rectOf(b), route, { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }) };
  });

  const width = PAD * 2 + (Math.max(0, ...positioned.map((p) => layer.get(p.id)!)) + 1) * COL_W;
  const height = PAD * 2 + Math.max(1, ...Array.from(rowInLayer.values())) * ROW_H;
  return { positioned, edges: laid, width, height };
}

/** True iff adding "`dependent` depends on `prereq`" would close a dependency
 * cycle — i.e. `prereq` already reaches `dependent` by following prerequisite
 * edges. Mirrors the Rust `dep_cycle_path` guard (the store is authoritative;
 * this only dims illegal picks in the board's pick-mode). Visited-set bounded. */
export function wouldCycle(edges: DepEdge[], dependent: string, prereq: string): boolean {
  const visited = new Set<string>();
  const stack: string[] = [prereq];
  while (stack.length > 0) {
    const id = stack.pop() as string;
    if (id === dependent) return true;
    if (visited.has(id)) continue;
    visited.add(id);
    // prerequisites of `id` are the tails of edges whose head is `id`.
    for (const e of edges) if (e.to === id) stack.push(e.from);
  }
  return false;
}
