//! The labeled clone corpus.
//!
//! Each [`super::Pair`] is sized above the default filters (min-lines >= 4,
//! min-nodes >= 8) so the snippet becomes a candidate inside `find_duplicates`.
//!
//! Measured Jaccard scores appear in comments as guidance. They were measured
//! at min-lines=1/min-nodes=1/threshold=0.0 against the real pipeline, and are
//! provided so reviewers do not need to re-run. Exact values shift by ±0.02
//! across oxc point-releases; the `in_floor=true` rows are chosen so the score
//! is > 0.05 from the 0.82 boundary on the correct side.

use super::{CloneType, Label, Pair};

pub const CORPUS: &[Pair] = &[
    // -------------------------------------------------------------------------
    // Type-1: exact copies (expected Jaccard ~1.0)
    // -------------------------------------------------------------------------
    Pair {
        name: "t1_exact_copy",
        clone_type: CloneType::Type1,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — byte-identical after normalization.
        in_floor: true,
        left: "\
export function processItems(items: Item[]): Item[] {
  const result: Item[] = [];
  for (const item of items) {
    if (item.active && item.score > 0) {
      result.push(item);
    }
  }
  return result;
}",
        right: "\
export function processItems(items: Item[]): Item[] {
  const result: Item[] = [];
  for (const item of items) {
    if (item.active && item.score > 0) {
      result.push(item);
    }
  }
  return result;
}",
    },
    Pair {
        name: "t1_exact_method",
        clone_type: CloneType::Type1,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — exact class/method copy. The Class and MethodDefinition
        // are both candidate roots; the method pair is the one that matches.
        in_floor: true,
        left: "\
export class WidgetService {
  collect(widgets: Widget[]): Map<string, number> {
    const table = new Map<string, number>();
    for (const widget of widgets) {
      if (widget.visible && widget.size > 0) {
        table.set(widget.id, widget.size);
      }
    }
    return table;
  }
}",
        right: "\
export class WidgetService {
  collect(widgets: Widget[]): Map<string, number> {
    const table = new Map<string, number>();
    for (const widget of widgets) {
      if (widget.visible && widget.size > 0) {
        table.set(widget.id, widget.size);
      }
    }
    return table;
  }
}",
    },
    // -------------------------------------------------------------------------
    // Type-2: renamed identifiers / changed literals — the core invariant.
    // All should score ~1.0 because the normalizer erases names and literals.
    // -------------------------------------------------------------------------
    Pair {
        name: "t2_renamed_fn",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — same structure, different function/param/var names.
        in_floor: true,
        left: "\
export function pickVisible(widgets: Widget[]): Widget[] {
  const found: Widget[] = [];
  for (const widget of widgets) {
    if (widget.visible && widget.score > 0) {
      found.push(widget);
    }
  }
  return found;
}",
        right: "\
export function selectEnabled(tasks: Task[]): Task[] {
  const chosen: Task[] = [];
  for (const task of tasks) {
    if (task.enabled && task.weight > 0) {
      chosen.push(task);
    }
  }
  return chosen;
}",
    },
    Pair {
        name: "t2_renamed_class",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — class method with renamed params and different class name.
        in_floor: true,
        left: "\
export class Registry {
  collect(units: Unit[]): Map<string, number> {
    const table = new Map<string, number>();
    for (const unit of units) {
      if (unit.active && unit.size > 0) {
        table.set(unit.key, unit.size);
      }
    }
    return table;
  }
}",
        right: "\
export class Catalog {
  gather(parts: Part[]): Map<string, number> {
    const index = new Map<string, number>();
    for (const part of parts) {
      if (part.listed && part.count > 0) {
        index.set(part.code, part.count);
      }
    }
    return index;
  }
}",
    },
    Pair {
        name: "t2_recursive",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — recursive function with renamed identifiers and
        // different literal values in the base case.
        in_floor: true,
        left: "\
export function sumList(items: number[]): number {
  if (items.length === 0) {
    return 0;
  }
  const head = items[0];
  const tail = items.slice(1);
  return head + sumList(tail);
}",
        right: "\
export function totalValues(nodes: number[]): number {
  if (nodes.length === 0) {
    return 0;
  }
  const first = nodes[0];
  const rest = nodes.slice(1);
  return first + totalValues(rest);
}",
    },
    Pair {
        name: "t2_interface",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — interface declarations with renamed properties.
        // TSInterfaceDeclaration is a candidate root.
        in_floor: true,
        left: "\
export interface UserProfile {
  id: string;
  name: string;
  email: string;
  age: number;
  active: boolean;
  createdAt: Date;
  updatedAt: Date;
}",
        right: "\
export interface ProductRecord {
  sku: string;
  title: string;
  vendor: string;
  price: number;
  inStock: boolean;
  createdAt: Date;
  updatedAt: Date;
}",
    },
    Pair {
        name: "t2_enum",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — enum declarations with renamed members.
        // TSEnumDeclaration is a candidate root.
        in_floor: true,
        left: "\
export enum OrderStatus {
  Pending = 'pending',
  Processing = 'processing',
  Shipped = 'shipped',
  Delivered = 'delivered',
  Cancelled = 'cancelled',
}",
        right: "\
export enum TaskState {
  Queued = 'queued',
  Running = 'running',
  Paused = 'paused',
  Completed = 'completed',
  Failed = 'failed',
}",
    },
    Pair {
        name: "t2_union_alias",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — type alias with a union type and renamed members.
        // TSTypeAliasDeclaration is a candidate root.
        in_floor: true,
        left: "\
export type ApiResponse<T> =
  | { status: 'ok'; data: T; requestId: string; timestamp: number }
  | { status: 'error'; code: number; message: string; retryable: boolean }
  | { status: 'pending'; jobId: string; estimatedMs: number };",
        right: "\
export type RpcResult<V> =
  | { kind: 'ok'; value: V; traceId: string; latencyMs: number }
  | { kind: 'failure'; errno: number; reason: string; retriable: boolean }
  | { kind: 'loading'; handle: string; timeoutMs: number };",
    },
    Pair {
        name: "t2_jsx_component",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "tsx",
        // Jaccard ~1.0 — TSX components with renamed props/vars and different
        // list-item content. JSX text nodes are erased (JSXText is dropped);
        // JSX element names are JSXIdentifier and also dropped.
        in_floor: true,
        left: "\
export function TagList(labels: Label[]) {
  return (
    <ul>
      {labels.map((label) => (
        <li key={label.id}>{label.text}</li>
      ))}
    </ul>
  );
}",
        right: "\
export function MenuList(entries: Entry[]) {
  return (
    <ul>
      {entries.map((entry) => (
        <li key={entry.id}>{entry.name}</li>
      ))}
    </ul>
  );
}",
    },
    // -------------------------------------------------------------------------
    // Type-3: near-miss structural variations.
    // These test the threshold boundary — some score above 0.82 (ExpectedDuplicate)
    // and some below (ExpectedDistinct).
    // -------------------------------------------------------------------------
    Pair {
        name: "t3_reordered_decls",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — the two const declarations inside the function body are
        // reordered. Because fingerprinting is set-based (pre-order, deduped),
        // the internal ordering of statements that share the same kind tags does
        // not change the set contents much; both the FunctionBody and Function
        // fingerprints differ but the bulk of sub-expression fingerprints match.
        // Comfortable above 0.82.
        in_floor: true,
        left: "\
export function buildReport(metrics: Metric[]): Report {
  const total = metrics.reduce((acc, m) => acc + m.value, 0);
  const count = metrics.length;
  const average = count > 0 ? total / count : 0;
  const items = metrics.filter((m) => m.value > average);
  return { total, count, average, items };
}",
        right: "\
export function buildReport(metrics: Metric[]): Report {
  const count = metrics.length;
  const total = metrics.reduce((acc, m) => acc + m.value, 0);
  const average = count > 0 ? total / count : 0;
  const items = metrics.filter((m) => m.value > average);
  return { total, count, average, items };
}",
    },
    Pair {
        name: "t3_extra_guard",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.72 — same core loop but the right adds an early-return guard
        // before the loop. This introduces extra nodes (IfStatement, ReturnStatement,
        // member access on length) that don't appear on the left, pulling the score
        // below 0.82.
        in_floor: true,
        left: "\
export function collectValid(records: Record[]): Record[] {
  const output: Record[] = [];
  for (const record of records) {
    if (record.valid && record.priority > 0) {
      output.push(record);
    }
  }
  return output;
}",
        right: "\
export function collectValid(records: Record[]): Record[] {
  const output: Record[] = [];
  if (records.length === 0) {
    return output;
  }
  for (const record of records) {
    if (record.valid && record.priority > 0) {
      output.push(record);
    }
  }
  return output;
}",
    },
    Pair {
        name: "t3_wrapped_condition",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.55 — left uses a simple if-else; right wraps the condition
        // in a try/catch, adding a TryStatement, CatchClause, and extra block
        // structure. Many parent-level fingerprints diverge.
        in_floor: true,
        left: "\
export function safeTransform(value: string): string {
  if (value.trim().length > 0) {
    return value.trim().toUpperCase();
  } else {
    return '';
  }
}",
        right: "\
export function safeTransform(value: string): string {
  try {
    if (value.trim().length > 0) {
      return value.trim().toUpperCase();
    } else {
      return '';
    }
  } catch {
    return '';
  }
}",
    },
    Pair {
        name: "t3_one_extra_stmt",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.78 — right has one extra logging statement. Because
        // fingerprints are a set, the additional unique statement kind
        // (ExpressionStatement containing a CallExpression) adds entries to the
        // right's set that aren't in the left's, pushing the score below 0.82.
        in_floor: true,
        left: "\
export function applyDiscount(price: number, rate: number): number {
  if (rate < 0 || rate > 1) {
    throw new Error('invalid rate');
  }
  const discount = price * rate;
  const result = price - discount;
  return result;
}",
        right: "\
export function applyDiscount(price: number, rate: number): number {
  if (rate < 0 || rate > 1) {
    throw new Error('invalid rate');
  }
  const discount = price * rate;
  const result = price - discount;
  console.log('discount applied', result);
  return result;
}",
    },
    // -------------------------------------------------------------------------
    // Type-4: semantic equivalents in different syntactic forms.
    // Out of scope — always ExpectedDistinct. The normalizer uses bare AstType
    // tags with no control-flow canonicalization; ForOfStatement and WhileStatement
    // are distinct even when they compute the same result.
    // -------------------------------------------------------------------------
    Pair {
        name: "t4_loop_vs_reduce",
        clone_type: CloneType::Type4,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.30 — for-of loop vs Array.reduce. The loop version has
        // ForOfStatement/VariableDeclaration/PushCall; the reduce version has
        // CallExpression/ArrowFunctionExpression — structurally very different.
        in_floor: true,
        left: "\
export function sumPositive(values: number[]): number {
  let total = 0;
  for (const value of values) {
    if (value > 0) {
      total = total + value;
    }
  }
  return total;
}",
        right: "\
export function sumPositive(values: number[]): number {
  return values.reduce((acc, value) => {
    if (value > 0) {
      return acc + value;
    }
    return acc;
  }, 0);
}",
    },
    Pair {
        name: "t4_switch_vs_ifelse",
        clone_type: CloneType::Type4,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.45 — switch statement vs if/else chain computing the same
        // result. SwitchStatement and SwitchCase vs IfStatement and AlternateClause
        // are structurally distinct tag vocabularies.
        in_floor: true,
        left: "\
export function getLabel(status: string): string {
  switch (status) {
    case 'active':
      return 'Active';
    case 'inactive':
      return 'Inactive';
    case 'pending':
      return 'Pending';
    default:
      return 'Unknown';
  }
}",
        right: "\
export function getLabel(status: string): string {
  if (status === 'active') {
    return 'Active';
  } else if (status === 'inactive') {
    return 'Inactive';
  } else if (status === 'pending') {
    return 'Pending';
  } else {
    return 'Unknown';
  }
}",
    },
    // -------------------------------------------------------------------------
    // Hard negatives: genuinely unrelated code. Must NOT match at 0.82.
    // -------------------------------------------------------------------------
    Pair {
        name: "hn_unrelated_getters",
        clone_type: CloneType::HardNegative,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.15 — two trivial getters accessing completely different
        // object shapes and returning different types.
        in_floor: true,
        left: "\
export function getUserDisplayName(user: User): string {
  if (user.preferredName) {
    return user.preferredName;
  }
  if (user.firstName && user.lastName) {
    return user.firstName + ' ' + user.lastName;
  }
  return user.email;
}",
        right: "\
export function getProductPrice(product: Product, currency: string): number {
  const rate = EXCHANGE_RATES[currency];
  if (rate === undefined) {
    throw new Error('unsupported currency');
  }
  return Math.round(product.basePrice * rate * 100) / 100;
}",
    },
    Pair {
        name: "hn_same_shape_diff_domain",
        clone_type: CloneType::HardNegative,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.10 — a parser and a renderer: both iterate an array and
        // build a result, but the internal method calls, member accesses, and
        // control-flow shapes are different enough to score well below 0.82.
        in_floor: true,
        left: "\
export function parseTokens(source: string): Token[] {
  const tokens: Token[] = [];
  let pos = 0;
  while (pos < source.length) {
    const ch = source.charCodeAt(pos);
    if (ch >= 65 && ch <= 90) {
      tokens.push({ kind: 'identifier', pos });
    }
    pos += 1;
  }
  return tokens;
}",
        right: "\
export function renderNodes(nodes: AstNode[], indent: number): string {
  let output = '';
  for (let i = 0; i < nodes.length; i += 1) {
    const node = nodes[i];
    output += ' '.repeat(indent) + node.tag + '\\n';
    if (node.children.length > 0) {
      output += renderNodes(node.children, indent + 2);
    }
  }
  return output;
}",
    },
    Pair {
        name: "hn_operator_only_additive",
        clone_type: CloneType::HardNegative,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.35 — left is purely additive arithmetic; right is
        // string manipulation with method calls. The `op:` markers for addition
        // vs method-call structure differ, and the child shapes diverge.
        in_floor: true,
        left: "\
export function computeTotal(a: number, b: number, c: number): number {
  const base = a + b;
  const scaled = base * c;
  const adjusted = scaled - a;
  const final = adjusted / b;
  return final;
}",
        right: "\
export function formatMessage(prefix: string, body: string, suffix: string): string {
  const trimmed = body.trim();
  const upper = trimmed.toUpperCase();
  const combined = prefix.concat(' ', upper);
  const result = combined.padEnd(suffix.length + combined.length, suffix);
  return result;
}",
    },
    Pair {
        name: "hn_distinct_max_vs_join",
        clone_type: CloneType::HardNegative,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.13 — a max-finder vs a string-joiner. Different loop
        // bodies, different initial values, different return shapes.
        in_floor: true,
        left: "\
export function findMax(values: number[]): number {
  if (values.length === 0) {
    throw new Error('empty array');
  }
  let max = values[0];
  for (let i = 1; i < values.length; i += 1) {
    if (values[i] > max) {
      max = values[i];
    }
  }
  return max;
}",
        right: "\
export function joinParts(parts: string[], separator: string): string {
  if (parts.length === 0) {
    return '';
  }
  let result = parts[0];
  for (let i = 1; i < parts.length; i += 1) {
    result = result + separator + parts[i];
  }
  return result;
}",
    },
    // -------------------------------------------------------------------------
    // Documented-surprise rows (in_floor=false).
    //
    // These rows document known boundary behaviors. Their scores land within
    // ~0.05 of 0.82, or they illustrate a design decision (JSX name blindness,
    // literal/case-body erasure, async marker) that a reviewer should understand.
    // They are EXCLUDED from the precision/recall floor computation so that a
    // small oxc version shift (±0.02 on the score) cannot break CI.
    // -------------------------------------------------------------------------
    Pair {
        name: "doc_jsx_tag_blind",
        clone_type: CloneType::Type2,
        label: Label::ExpectedDuplicate,
        ext: "tsx",
        // Jaccard ~1.0 — components that differ only in JSX element names
        // (ul/li vs div/span). JSXIdentifier is erased by is_dropped; element
        // names are identifiers. This is intentional: element names are the same
        // class of rename that the normalizer treats as invariant everywhere.
        // in_floor=false only because it is a documented-surprise row, not
        // because the score is near the threshold (it is actually ~1.0).
        in_floor: false,
        left: "\
export function ListLayout(items: Item[]) {
  return (
    <ul className=\"list\">
      {items.map((item) => (
        <li key={item.id} className=\"item\">{item.label}</li>
      ))}
    </ul>
  );
}",
        right: "\
export function GridLayout(items: Item[]) {
  return (
    <div className=\"grid\">
      {items.map((item) => (
        <span key={item.id} className=\"cell\">{item.label}</span>
      ))}
    </div>
  );
}",
    },
    Pair {
        name: "doc_public_private",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~0.83-0.88 — two class methods that are identical except one
        // is `public` and the other is `private`. The accessibility modifier
        // becomes a `mod:public` / `mod:private` marker leaf; only 2 fingerprints
        // in the set differ. Score = (n-2)/(n+2) which is above 0.82 for any
        // method with >= 10 distinct fingerprints.
        //
        // This is a knife-edge case: is a visibility-only delta a "duplicate"?
        // The answer is a product decision; at the default threshold 0.82 it IS
        // reported. Labeled ExpectedDuplicate to match the tool's current behavior,
        // but marked in_floor=false because the exact score depends on body size
        // and could shift across oxc releases.
        in_floor: false,
        left: "\
export class DataService {
  public transform(records: DataRecord[]): DataRecord[] {
    const result: DataRecord[] = [];
    for (const record of records) {
      if (record.enabled && record.value > 0) {
        result.push(record);
      }
    }
    return result;
  }
}",
        right: "\
export class DataService {
  private transform(records: DataRecord[]): DataRecord[] {
    const result: DataRecord[] = [];
    for (const record of records) {
      if (record.enabled && record.value > 0) {
        result.push(record);
      }
    }
    return result;
  }
}",
    },
    Pair {
        name: "doc_async_sync",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDistinct,
        ext: "ts",
        // Jaccard ~0.80 — async vs sync version of the same function. The `async`
        // keyword adds a `mod:async` marker leaf to the `Function` frame; the
        // `await` inside adds an `AwaitExpression` node. Together these add ~2-3
        // fingerprints to the async side that are absent from the sync side,
        // pulling the score to ~0.80, just below the 0.82 threshold.
        //
        // in_floor=false: the score is within 0.03 of 0.82 and could cross over
        // on a different oxc version or a richer body. The label is ExpectedDistinct
        // to reflect current behavior at the default threshold.
        in_floor: false,
        left: "\
export function fetchData(url: string): Response {
  const response = makeRequest(url);
  if (response.status !== 200) {
    throw new Error('request failed');
  }
  const data = parseBody(response.body);
  return data;
}",
        right: "\
export async function fetchData(url: string): Promise<Response> {
  const response = await makeRequest(url);
  if (response.status !== 200) {
    throw new Error('request failed');
  }
  const data = parseBody(response.body);
  return data;
}",
    },
    Pair {
        name: "doc_switch_collapse",
        clone_type: CloneType::Type3,
        label: Label::ExpectedDuplicate,
        ext: "ts",
        // Jaccard ~1.0 — two switch statements with the same number of cases
        // and the same per-case statement shape but entirely different case-label
        // literals and return values. Literal erasure (is_dropped on
        // NumericLiteral/StringLiteral) collapses all N identical-shaped case arms
        // to ONE set entry, so the two switch functions produce byte-identical
        // fingerprint sets.
        //
        // This is a documented limitation (P1-3 in the plan): two dispatch tables
        // with different logic look identical to the set-Jaccard normalizer because
        // only case-arm COUNT and STATEMENT SHAPE survive. Labeled ExpectedDuplicate
        // because the tool currently DOES report it, and this documents that fact.
        // in_floor=false because this is an intentional surprise, not a stable
        // quality floor row.
        in_floor: false,
        left: "\
export function getErrorCode(kind: ErrorKind): number {
  switch (kind) {
    case ErrorKind.NotFound:
      return 404;
    case ErrorKind.Forbidden:
      return 403;
    case ErrorKind.ServerError:
      return 500;
    default:
      return 0;
  }
}",
        right: "\
export function getSuccessCode(kind: SuccessKind): number {
  switch (kind) {
    case SuccessKind.Created:
      return 201;
    case SuccessKind.Accepted:
      return 202;
    case SuccessKind.NoContent:
      return 204;
    default:
      return 200;
  }
}",
    },
];
