//! Normalizes an OXC AST into a [`NormalizedNode`] tree, rebuilt on the OXC
//! `Visit` trait.
//!
//! The contract mirrors the reference: identifiers and literal values are
//! dropped, structural node-kind tags (the bare `AstType` debug name) are kept,
//! and operator/modifier markers are added as sorted leaf children so
//! distinctions like `+` vs `===` or `public` vs `private` survive into the
//! fingerprint set.
//!
//! The exact tag vocabulary is OXC's `AstType` names, which differ from the
//! reference's TypeScript `SyntaxKind` names. Each tool is internally
//! consistent; absolute node counts and scores are not expected to match the
//! reference numerically.

use oxc_ast::AstKind;
use oxc_ast::ast::{
    AccessorProperty, Class, FormalParameter, Function, MethodDefinition, MethodDefinitionType,
    PropertyDefinition, PropertyDefinitionType,
};
use oxc_ast_visit::Visit;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::operator::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

use std::collections::HashSet;

use crate::normalized_node::NormalizedNode;

/// Resolves the OXC `SourceType` for a file path. `.tsx` enables JSX; `.ts`,
/// `.mts`, and `.cts` parse with the TypeScript grammar. The finder only ever
/// passes those four extensions, so an unknown extension is an internal
/// invariant violation; it is surfaced to the caller as `None` rather than
/// panicking, and the caller maps it to a parse error.
pub fn source_type_for(path: &str) -> Option<SourceType> {
    SourceType::from_path(path).ok()
}

/// A candidate-root declaration captured during the walk, with its span and
/// pre-computed structural metrics.
///
/// All three metrics (`node_count`, `depth`, `fingerprint_hashes`) are computed
/// once at finalization (`leave_node`) directly from the just-built
/// `NormalizedNode`, before that node is moved into the parent frame. This
/// eliminates the deep `node.clone()` that previously copied the entire
/// subtree into each `CandidateRoot`.
pub struct CandidateRoot {
    pub start: u32,
    pub end: u32,
    /// Total node count of the normalized subtree (includes marker leaves).
    pub node_count: usize,
    /// Maximum tree depth (a lone leaf = 1).
    pub depth: usize,
    /// Pre-order Merkle-hash set for every subtree; used for Jaccard scoring.
    pub fingerprint_hashes: HashSet<u64>,
    /// String fingerprint set, available in test builds only. Production code
    /// uses `fingerprint_hashes` for all comparisons.
    #[cfg(test)]
    pub fingerprints_str: HashSet<String>,
}

/// A partially built node on the visitor stack.
struct Frame {
    tag: String,
    ast_type_tag: &'static str,
    span_start: u32,
    span_end: u32,
    is_candidate_root: bool,
    markers: Vec<String>,
    children: Vec<NormalizedNode>,
}

/// Walks an OXC AST building [`NormalizedNode`] trees and collecting every
/// candidate-root declaration that the finder will turn into an entry.
pub struct NormalizerVisitor {
    stack: Vec<Frame>,
    candidates: Vec<CandidateRoot>,
}

impl NormalizerVisitor {
    pub fn new() -> Self {
        Self {
            stack: Vec::new(),
            candidates: Vec::new(),
        }
    }

    /// Consumes the visitor, returning the collected candidate roots in
    /// source order (the order their declarations close).
    pub fn into_candidates(self) -> Vec<CandidateRoot> {
        self.candidates
    }
}

impl Default for NormalizerVisitor {
    fn default() -> Self {
        Self::new()
    }
}

/// The bare `AstType` debug name for a kind, e.g. `"Function"`,
/// `"BinaryExpression"`. Debug names are used (not `debug_name`, which is absent
/// in release builds).
fn tag_for(kind: &AstKind) -> String {
    format!("{:?}", kind.ty())
}

/// True for node kinds whose tag/value carries no structural meaning and is
/// erased entirely (subtree not descended). Identifiers and literal values are
/// dropped so renaming and literal changes are invariant.
fn is_dropped(kind: &AstKind) -> bool {
    matches!(
        kind,
        AstKind::IdentifierName(_)
            | AstKind::IdentifierReference(_)
            | AstKind::BindingIdentifier(_)
            | AstKind::LabelIdentifier(_)
            | AstKind::PrivateIdentifier(_)
            | AstKind::JSXIdentifier(_)
            | AstKind::StringLiteral(_)
            | AstKind::NumericLiteral(_)
            | AstKind::BigIntLiteral(_)
            | AstKind::RegExpLiteral(_)
            | AstKind::BooleanLiteral(_)
            | AstKind::NullLiteral(_)
            | AstKind::TemplateElement(_)
            | AstKind::JSXText(_)
    )
}

/// Candidate-root declarations: independent comparison units.
fn is_candidate_root(kind: &AstKind) -> bool {
    matches!(
        kind,
        AstKind::Function(_)
            | AstKind::ArrowFunctionExpression(_)
            | AstKind::Class(_)
            | AstKind::MethodDefinition(_)
            | AstKind::TSInterfaceDeclaration(_)
            | AstKind::TSTypeAliasDeclaration(_)
            | AstKind::TSEnumDeclaration(_)
    )
}

fn accessibility_marker(
    accessibility: Option<oxc_ast::ast::TSAccessibility>,
) -> Option<&'static str> {
    use oxc_ast::ast::TSAccessibility;
    accessibility.map(|a| match a {
        TSAccessibility::Public => "mod:public",
        TSAccessibility::Private => "mod:private",
        TSAccessibility::Protected => "mod:protected",
    })
}

fn function_markers(func: &Function) -> Vec<String> {
    // Decl/expr distinction (FunctionType) is carried by child structure, not a
    // marker, matching the bare-AstType-name scheme.
    let mut markers = Vec::new();
    if func.r#async {
        markers.push("mod:async".to_string());
    }
    if func.declare {
        markers.push("mod:declare".to_string());
    }
    markers
}

fn class_markers(class: &Class) -> Vec<String> {
    // Decl/expr distinction (ClassType) is carried by child structure.
    let mut markers = Vec::new();
    if class.r#abstract {
        markers.push("mod:abstract".to_string());
    }
    if class.declare {
        markers.push("mod:declare".to_string());
    }
    markers
}

fn method_markers(method: &MethodDefinition) -> Vec<String> {
    let mut markers = Vec::new();
    if method.r#static {
        markers.push("mod:static".to_string());
    }
    if method.r#override {
        markers.push("mod:override".to_string());
    }
    if method.r#type == MethodDefinitionType::TSAbstractMethodDefinition {
        markers.push("mod:abstract".to_string());
    }
    if let Some(marker) = accessibility_marker(method.accessibility) {
        markers.push(marker.to_string());
    }
    markers
}

fn property_markers(property: &PropertyDefinition) -> Vec<String> {
    let mut markers = Vec::new();
    if property.r#static {
        markers.push("mod:static".to_string());
    }
    if property.readonly {
        markers.push("mod:readonly".to_string());
    }
    if property.declare {
        markers.push("mod:declare".to_string());
    }
    if property.r#override {
        markers.push("mod:override".to_string());
    }
    if property.r#type == PropertyDefinitionType::TSAbstractPropertyDefinition {
        markers.push("mod:abstract".to_string());
    }
    if let Some(marker) = accessibility_marker(property.accessibility) {
        markers.push(marker.to_string());
    }
    markers
}

fn accessor_markers(accessor: &AccessorProperty) -> Vec<String> {
    let mut markers = Vec::new();
    if accessor.r#static {
        markers.push("mod:static".to_string());
    }
    if accessor.r#override {
        markers.push("mod:override".to_string());
    }
    if let Some(marker) = accessibility_marker(accessor.accessibility) {
        markers.push(marker.to_string());
    }
    markers
}

/// Modifier markers for a parameter property such as
/// `constructor(private readonly x: T)`. The reference applies `ts.getModifiers`
/// to every node, so an accessibility/`readonly`/`override` on a constructor
/// parameter contributes structure; mirror that here. A plain parameter carries
/// none of these and yields no markers.
fn parameter_markers(param: &FormalParameter) -> Vec<String> {
    let mut markers = Vec::new();
    if param.readonly {
        markers.push("mod:readonly".to_string());
    }
    if param.r#override {
        markers.push("mod:override".to_string());
    }
    if let Some(marker) = accessibility_marker(param.accessibility) {
        markers.push(marker.to_string());
    }
    markers
}

/// Markers read from the typed node behind an `AstKind`: operator markers for
/// expressions and modifier markers for declarations/members. Export/default
/// markers are synthesized from the enclosing frame, not here.
fn markers_for(kind: &AstKind) -> Vec<String> {
    match kind {
        AstKind::Function(func) => function_markers(func),
        AstKind::ArrowFunctionExpression(arrow) => {
            if arrow.r#async {
                vec!["mod:async".to_string()]
            } else {
                Vec::new()
            }
        }
        AstKind::Class(class) => class_markers(class),
        AstKind::MethodDefinition(method) => method_markers(method),
        AstKind::PropertyDefinition(property) => property_markers(property),
        AstKind::AccessorProperty(accessor) => accessor_markers(accessor),
        AstKind::FormalParameter(param) => parameter_markers(param),
        AstKind::TSInterfaceDeclaration(decl) => {
            if decl.declare {
                vec!["mod:declare".to_string()]
            } else {
                Vec::new()
            }
        }
        AstKind::TSTypeAliasDeclaration(decl) => {
            if decl.declare {
                vec!["mod:declare".to_string()]
            } else {
                Vec::new()
            }
        }
        AstKind::TSEnumDeclaration(decl) => {
            let mut markers = Vec::new();
            if decl.r#const {
                markers.push("mod:const".to_string());
            }
            if decl.declare {
                markers.push("mod:declare".to_string());
            }
            markers
        }
        AstKind::BinaryExpression(expr) => {
            vec![format!("op:{}", binary_operator_name(expr.operator))]
        }
        AstKind::UnaryExpression(expr) => {
            vec![format!("op:{}", unary_operator_name(expr.operator))]
        }
        AstKind::UpdateExpression(expr) => {
            // Distinguish prefix (++i) from postfix (i++) so their fingerprint
            // sets differ: `mod:prefix` or `mod:postfix` in addition to the
            // operator name.  Both markers are sorted with the others in
            // `leave_node`, preserving the canonical marker order.
            let fixity = if expr.prefix {
                "mod:prefix"
            } else {
                "mod:postfix"
            };
            vec![
                format!("op:{}", update_operator_name(expr.operator)),
                fixity.to_string(),
            ]
        }
        AstKind::LogicalExpression(expr) => {
            vec![format!("op:{}", logical_operator_name(expr.operator))]
        }
        AstKind::AssignmentExpression(expr) => {
            vec![format!("op:{}", assignment_operator_name(expr.operator))]
        }
        _ => Vec::new(),
    }
}

fn binary_operator_name(op: BinaryOperator) -> String {
    format!("{op:?}")
}
fn unary_operator_name(op: UnaryOperator) -> String {
    format!("{op:?}")
}
fn update_operator_name(op: UpdateOperator) -> String {
    format!("{op:?}")
}
fn logical_operator_name(op: LogicalOperator) -> String {
    format!("{op:?}")
}
fn assignment_operator_name(op: AssignmentOperator) -> String {
    format!("{op:?}")
}

impl<'a> Visit<'a> for NormalizerVisitor {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        // Invariant: dropped kinds never reach the generic node path because
        // their `visit_*` methods are overridden to no-ops (see the bottom of
        // this impl), so neither `enter_node` nor `leave_node` is called for
        // them. The guard here and the matching one in `leave_node` are a
        // paired defensive assertion of that invariant: if it is ever broken
        // (a new dropped kind added without its no-op override) the two stay in
        // lockstep -- no frame is pushed and none is popped -- so the stack is
        // never corrupted. Removing one without the other would break that.
        if is_dropped(&kind) {
            return;
        }
        let span = kind.span();
        // A `MethodDefinition` wraps an inner `Function` (its `value`). The
        // method is the single candidate root; the inner function is normalized
        // as structure but is not a standalone entry, matching the reference's
        // one-entry-per-method semantics (TS models a method body as the method
        // itself, not a nested function expression).
        let parent_is_method = matches!(
            self.stack.last(),
            Some(frame) if frame.ast_type_tag == "MethodDefinition"
        );
        let is_candidate_root =
            is_candidate_root(&kind) && !(matches!(kind, AstKind::Function(_)) && parent_is_method);
        self.stack.push(Frame {
            tag: tag_for(&kind),
            ast_type_tag: ast_type_tag(&kind),
            span_start: span.start,
            span_end: span.end,
            is_candidate_root,
            markers: markers_for(&kind),
            children: Vec::new(),
        });
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        // Paired with the guard in `enter_node`; see its comment. Kept in
        // lockstep so the push/pop balance holds even if the dropped-kind
        // invariant is ever violated.
        if is_dropped(&kind) {
            return;
        }
        let Some(mut frame) = self.stack.pop() else {
            return;
        };

        // Synthesize export/default markers from the enclosing Export* frame.
        if let Some(parent) = self.stack.last() {
            match parent.ast_type_tag {
                "ExportNamedDeclaration" => frame.markers.push("mod:export".to_string()),
                "ExportDefaultDeclaration" => {
                    frame.markers.push("mod:export".to_string());
                    frame.markers.push("mod:default".to_string());
                }
                _ => {}
            }
        }

        // Marker leaves first (sorted among themselves), then structural
        // children in walk order.
        frame.markers.sort();
        let mut children = Vec::with_capacity(frame.markers.len() + frame.children.len());
        for marker in &frame.markers {
            children.push(NormalizedNode::leaf(marker.clone()));
        }
        children.append(&mut frame.children);
        let node = NormalizedNode::new(frame.tag, children);

        if frame.is_candidate_root {
            // Compute structural metrics from the just-built node before moving
            // it into the parent frame. This is the single walk over the subtree
            // that produces all three values the finder needs, eliminating the
            // deep node.clone() that previously duplicated the whole tree.
            self.candidates.push(CandidateRoot {
                start: frame.span_start,
                end: frame.span_end,
                node_count: node.node_count(),
                depth: node.depth(),
                fingerprint_hashes: node.fingerprint_hashes(),
                #[cfg(test)]
                fingerprints_str: node.fingerprints(),
            });
        }

        match self.stack.last_mut() {
            Some(parent) => parent.children.push(node),
            None => {
                // Root-level structural node (e.g. Program): discard, its
                // candidate descendants were already collected.
            }
        }
    }

    // Dropped kinds: override their visit_* to no-ops so the walk neither
    // enters the node nor descends into its (already value-only) subtree.
    fn visit_identifier_name(&mut self, _it: &oxc_ast::ast::IdentifierName<'a>) {}
    fn visit_identifier_reference(&mut self, _it: &oxc_ast::ast::IdentifierReference<'a>) {}
    fn visit_binding_identifier(&mut self, _it: &oxc_ast::ast::BindingIdentifier<'a>) {}
    fn visit_label_identifier(&mut self, _it: &oxc_ast::ast::LabelIdentifier<'a>) {}
    fn visit_private_identifier(&mut self, _it: &oxc_ast::ast::PrivateIdentifier<'a>) {}
    fn visit_jsx_identifier(&mut self, _it: &oxc_ast::ast::JSXIdentifier<'a>) {}
    fn visit_string_literal(&mut self, _it: &oxc_ast::ast::StringLiteral<'a>) {}
    fn visit_numeric_literal(&mut self, _it: &oxc_ast::ast::NumericLiteral<'a>) {}
    fn visit_big_int_literal(&mut self, _it: &oxc_ast::ast::BigIntLiteral<'a>) {}
    fn visit_reg_exp_literal(&mut self, _it: &oxc_ast::ast::RegExpLiteral<'a>) {}
    fn visit_boolean_literal(&mut self, _it: &oxc_ast::ast::BooleanLiteral) {}
    fn visit_null_literal(&mut self, _it: &oxc_ast::ast::NullLiteral) {}
    fn visit_template_element(&mut self, _it: &oxc_ast::ast::TemplateElement<'a>) {}
    fn visit_jsx_text(&mut self, _it: &oxc_ast::ast::JSXText<'a>) {}
}

/// A `&'static str` form of the bare `AstType` name, used for cheap parent-tag
/// comparison (export/default synthesis) without allocating.
fn ast_type_tag(kind: &AstKind) -> &'static str {
    match kind {
        AstKind::ExportNamedDeclaration(_) => "ExportNamedDeclaration",
        AstKind::ExportDefaultDeclaration(_) => "ExportDefaultDeclaration",
        AstKind::MethodDefinition(_) => "MethodDefinition",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_allocator::Allocator;
    use oxc_ast_visit::Visit;
    use oxc_parser::Parser;
    use std::collections::HashSet;

    /// Parses `source` and returns the string fingerprint set of the first
    /// candidate-root declaration, using the pre-computed `fingerprints_str`
    /// field on `CandidateRoot`.
    fn fingerprints(source: &str) -> HashSet<String> {
        let allocator = Allocator::default();
        let source_type = SourceType::from_path("probe.ts").expect("known extension");
        let ret = Parser::new(&allocator, source, source_type).parse();
        assert!(!ret.panicked, "parser panicked on probe source");
        let mut visitor = NormalizerVisitor::new();
        visitor.visit_program(&ret.program);
        visitor
            .into_candidates()
            .into_iter()
            .next()
            .map(|c| c.fingerprints_str)
            .expect("no candidate-root declaration found in probe source")
    }

    /// Parses `source` and returns the first candidate-root's pre-computed
    /// `(node_count, fingerprints_str)` -- the two values the
    /// `counts_export_and_operator_marker_leaves` test needs.
    fn first_candidate_metrics(source: &str) -> (usize, HashSet<String>) {
        let allocator = Allocator::default();
        let source_type = SourceType::from_path("probe.ts").expect("known extension");
        let ret = Parser::new(&allocator, source, source_type).parse();
        assert!(!ret.panicked, "parser panicked on probe source");
        let mut visitor = NormalizerVisitor::new();
        visitor.visit_program(&ret.program);
        visitor
            .into_candidates()
            .into_iter()
            .next()
            .map(|c| (c.node_count, c.fingerprints_str))
            .expect("no candidate-root declaration found in probe source")
    }

    fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
        let intersection = a.iter().filter(|fp| b.contains(*fp)).count();
        let union = a.len() + b.iter().filter(|fp| !a.contains(*fp)).count();
        if union == 0 {
            0.0
        } else {
            intersection as f64 / union as f64
        }
    }

    #[test]
    fn invariant_under_identifier_renaming() {
        let first = fingerprints(
            "function grow(source: number[]): number[] {\n  const result: number[] = [];\n  for (const value of source) {\n    if (value > 0) {\n      result.push(value + 1);\n    }\n  }\n  return result;\n}",
        );
        let second = fingerprints(
            "function scan(feed: number[]): number[] {\n  const gathered: number[] = [];\n  for (const entry of feed) {\n    if (entry > 0) {\n      gathered.push(entry + 1);\n    }\n  }\n  return gathered;\n}",
        );
        assert_eq!(first, second);
    }

    #[test]
    fn invariant_under_literal_value_renaming() {
        let a = fingerprints("function f(): string { const x = \"red\"; return x + \"blue\"; }");
        let b = fingerprints("function g(): string { const y = \"green\"; return y + \"amber\"; }");
        assert_eq!(a, b);
    }

    #[test]
    fn distinguishes_operators_via_markers() {
        let add = fingerprints("function f(a: number, b: number): number { return a + b; }");
        let mul = fingerprints("function g(a: number, b: number): number { return a * b; }");
        assert!(add.contains("op:Addition"));
        assert!(mul.contains("op:Multiplication"));
        assert!(!add.contains("op:Multiplication"));
    }

    #[test]
    fn counts_export_and_operator_marker_leaves() {
        let (nc, fps) =
            first_candidate_metrics("export function f(a: number): number { return -a; }");
        assert!(fps.contains("mod:export"));
        assert!(fps.contains("op:UnaryNegation"));
        assert!(nc > 0);
    }

    #[test]
    fn parameter_property_modifiers_become_markers() {
        // The reference applies modifiers to every node, so a constructor
        // parameter property contributes mod:* markers. The class is the first
        // candidate root, and the parameter markers are nested inside it.
        let fps =
            fingerprints("class Account {\n  constructor(private readonly balance: number) {}\n}");
        assert!(fps.contains("mod:private"), "fingerprints: {fps:?}");
        assert!(fps.contains("mod:readonly"), "fingerprints: {fps:?}");
    }

    #[test]
    fn plain_parameter_has_no_modifier_markers() {
        // A non-parameter-property parameter carries no accessibility/readonly,
        // so no mod:* parameter markers are emitted for it.
        let fps = fingerprints("function f(balance: number): number { return balance; }");
        assert!(!fps.contains("mod:private"), "fingerprints: {fps:?}");
        assert!(!fps.contains("mod:readonly"), "fingerprints: {fps:?}");
    }

    #[test]
    fn jaccard_symmetry_holds() {
        let left = fingerprints("function inc(step: number): number { return step + 1; }");
        let right = fingerprints("function bump(gap: number): number { return gap + 2; }");
        let ab = jaccard(&left, &right);
        let ba = jaccard(&right, &left);
        assert!((ab - ba).abs() < 1e-12);
    }

    // --- Language surface: candidate-root collection ---

    #[test]
    fn interface_is_a_candidate_root() {
        // A TSInterfaceDeclaration is a candidate root; parsing it must not
        // panic and must yield exactly one candidate with a non-empty fingerprint set.
        let candidates = all_candidates(
            "interface Shape {\n  area(): number;\n  perimeter(): number;\n  label: string;\n}",
        );
        assert_eq!(
            candidates.len(),
            1,
            "expected one candidate for an interface"
        );
        assert!(
            !candidates[0].fingerprints_str.is_empty(),
            "interface produced an empty fingerprint set"
        );
    }

    #[test]
    fn type_alias_is_a_candidate_root() {
        // A TSTypeAliasDeclaration is a candidate root; a union alias must
        // parse and produce a non-empty fingerprint set.
        let candidates =
            all_candidates("type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };");
        assert_eq!(
            candidates.len(),
            1,
            "expected one candidate for a type alias"
        );
        assert!(!candidates[0].fingerprints_str.is_empty());
    }

    #[test]
    fn enum_is_a_candidate_root() {
        // A TSEnumDeclaration is a candidate root; parsing an enum with several
        // members must not panic and must yield one candidate.
        let candidates =
            all_candidates("enum Direction {\n  North,\n  South,\n  East,\n  West,\n}");
        assert_eq!(candidates.len(), 1, "expected one candidate for an enum");
        assert!(!candidates[0].fingerprints_str.is_empty());
    }

    #[test]
    fn const_enum_emits_mod_const_marker() {
        // A `const enum` must carry the `mod:const` marker so it is
        // structurally distinct from a plain `enum`.
        let plain = fingerprints("enum Color { Red, Green, Blue }");
        let const_e = fingerprints("const enum Color { Red, Green, Blue }");
        assert!(
            const_e.contains("mod:const"),
            "const enum missing mod:const marker: {const_e:?}"
        );
        assert!(
            !plain.contains("mod:const"),
            "plain enum should not carry mod:const: {plain:?}"
        );
        assert_ne!(
            plain, const_e,
            "const enum and plain enum should have different fingerprint sets"
        );
    }

    #[test]
    fn async_function_emits_mod_async_marker() {
        let sync_fp = fingerprints(
            "function fetch(url: string): string {\n  const r = request(url);\n  return r;\n}",
        );
        let async_fp = fingerprints(
            "async function fetch(url: string): Promise<string> {\n  const r = request(url);\n  return r;\n}",
        );
        assert!(
            async_fp.contains("mod:async"),
            "async function missing mod:async marker: {async_fp:?}"
        );
        assert!(
            !sync_fp.contains("mod:async"),
            "sync function should not carry mod:async: {sync_fp:?}"
        );
    }

    #[test]
    fn abstract_class_emits_mod_abstract_marker() {
        // An abstract class must carry `mod:abstract`; a concrete class must not.
        let concrete = fingerprints(
            "class Animal {\n  name: string;\n  speak(): string { return this.name; }\n}",
        );
        let abst = fingerprints(
            "abstract class Animal {\n  name: string;\n  abstract speak(): string;\n}",
        );
        assert!(
            abst.contains("mod:abstract"),
            "abstract class missing mod:abstract: {abst:?}"
        );
        assert!(
            !concrete.contains("mod:abstract"),
            "concrete class should not carry mod:abstract: {concrete:?}"
        );
    }

    #[test]
    fn static_method_emits_mod_static_marker() {
        let fps = fingerprints(
            "class Counter {\n  static increment(n: number): number {\n    return n + 1;\n  }\n}",
        );
        assert!(
            fps.contains("mod:static"),
            "static method missing mod:static marker: {fps:?}"
        );
    }

    #[test]
    fn getter_method_parses_without_panic() {
        // A `get` accessor method must parse and produce a candidate root
        // (the class is the outermost candidate root for this fixture).
        let candidates = all_candidates(
            "class Box {\n  private _value: number = 0;\n  get value(): number {\n    return this._value;\n  }\n  set value(v: number) {\n    this._value = v;\n  }\n}",
        );
        // At minimum the class is a candidate root.
        assert!(
            !candidates.is_empty(),
            "getter/setter class produced no candidate roots"
        );
        // No panic reaching this point verifies robustness.
    }

    #[test]
    fn generic_function_parses_without_panic() {
        // A function with a type-parameter declaration must parse and normalise
        // without panicking; identifiers and type literals are dropped, structure
        // survives.
        let fps = fingerprints("function identity<T>(value: T): T {\n  return value;\n}");
        assert!(
            !fps.is_empty(),
            "generic function produced an empty fingerprint set"
        );
    }

    #[test]
    fn optional_chaining_parses_without_panic() {
        // Optional-chaining expressions (`a?.b?.c()`) parse and normalise
        // without panic.  The candidate root is the enclosing function.
        let fps = fingerprints(
            "function getLabel(node: Node | null): string {\n  return node?.meta?.label ?? \"\";\n}",
        );
        assert!(
            !fps.is_empty(),
            "optional-chaining function produced an empty fingerprint set"
        );
    }

    #[test]
    fn decorator_class_parses_without_panic() {
        // Classes decorated with `@decorator` must parse without panicking.
        // The class is the candidate root; reaching its fingerprint set is the
        // acceptance criterion.
        let candidates = all_candidates(
            "@Injectable()\nclass Service {\n  constructor(private repo: Repo) {}\n  find(id: number): Item {\n    return this.repo.get(id);\n  }\n}",
        );
        assert!(
            !candidates.is_empty(),
            "decorated class produced no candidate roots"
        );
    }

    // --- Literal invariance: boolean and null ---

    #[test]
    fn invariant_under_boolean_literal_value() {
        // BooleanLiteral is in is_dropped, so changing `true` to `false` must
        // not change the fingerprint set.
        let a = fingerprints("function check(x: number): boolean { return x > 0 ? true : false; }");
        let b = fingerprints("function check(x: number): boolean { return x > 0 ? false : true; }");
        assert_eq!(a, b, "boolean literal values must not affect fingerprints");
    }

    #[test]
    fn invariant_under_null_literal() {
        // NullLiteral is in is_dropped, so a function returning null and one
        // returning a different literal must have equal fingerprint sets.
        let with_null = fingerprints(
            "function maybe(flag: boolean): string | null {\n  if (flag) { return \"yes\"; }\n  return null;\n}",
        );
        let without_null = fingerprints(
            "function maybe(flag: boolean): string | null {\n  if (flag) { return \"no\"; }\n  return null;\n}",
        );
        assert_eq!(
            with_null, without_null,
            "null literal must not affect fingerprints"
        );
    }

    #[test]
    fn invariant_under_numeric_literal_value() {
        // NumericLiteral is in is_dropped; changing 42 to 99 must not change
        // the fingerprint set.
        let a = fingerprints("function shift(x: number): number { return x + 42; }");
        let b = fingerprints("function shift(x: number): number { return x + 99; }");
        assert_eq!(a, b, "numeric literal values must not affect fingerprints");
    }

    // --- Prefix vs postfix increment/decrement ---

    #[test]
    fn distinguishes_prefix_vs_postfix_increment() {
        // ++i (prefix) and i++ (postfix) must produce DIFFERENT fingerprint sets
        // because the normalizer emits `mod:prefix`/`mod:postfix` in addition
        // to the operator name.  Both must carry the shared `op:Increment` marker
        // so the operator kind is still visible.
        let prefix = fingerprints(
            "function inc(arr: number[]): void {\n  for (let i = 0; i < arr.length; ++i) {\n    arr[i] = arr[i] + 1;\n  }\n}",
        );
        let postfix = fingerprints(
            "function inc(arr: number[]): void {\n  for (let i = 0; i < arr.length; i++) {\n    arr[i] = arr[i] + 1;\n  }\n}",
        );
        assert!(
            prefix.contains("mod:prefix"),
            "prefix ++i missing mod:prefix marker: {prefix:?}"
        );
        assert!(
            postfix.contains("mod:postfix"),
            "postfix i++ missing mod:postfix marker: {postfix:?}"
        );
        assert!(
            prefix.contains("op:Increment"),
            "prefix ++i missing op:Increment marker: {prefix:?}"
        );
        assert!(
            postfix.contains("op:Increment"),
            "postfix i++ missing op:Increment marker: {postfix:?}"
        );
        assert_ne!(
            prefix, postfix,
            "prefix ++i and postfix i++ must have different fingerprint sets"
        );
    }

    #[test]
    fn distinguishes_prefix_vs_postfix_decrement() {
        // --i and i-- must produce different fingerprint sets via the same
        // mod:prefix / mod:postfix mechanism.
        let prefix = fingerprints("function dec(n: number): number { --n; return n; }");
        let postfix = fingerprints("function dec(n: number): number { n--; return n; }");
        assert!(
            prefix.contains("mod:prefix"),
            "prefix --i missing mod:prefix: {prefix:?}"
        );
        assert!(
            postfix.contains("mod:postfix"),
            "postfix i-- missing mod:postfix: {postfix:?}"
        );
        assert_ne!(
            prefix, postfix,
            "--i and i-- must have different fingerprint sets"
        );
    }

    // --- Marker-sort canonicalization ---

    #[test]
    fn marker_sort_canonicalization_at_leave_node() {
        // The leave_node sorts markers before building the child list. Two
        // structurally identical functions -- one exported as default, one not --
        // must produce different fingerprint sets (because the export markers
        // differ), and the exported one must carry both `mod:default` and
        // `mod:export` in a deterministic sorted order.
        let plain = fingerprints(
            "function work(items: number[]): number {\n  let sum = 0;\n  for (const x of items) { sum = sum + x; }\n  return sum;\n}",
        );
        let exported_default = fingerprints(
            "export default function work(items: number[]): number {\n  let sum = 0;\n  for (const x of items) { sum = sum + x; }\n  return sum;\n}",
        );
        assert!(
            exported_default.contains("mod:export"),
            "export default function missing mod:export: {exported_default:?}"
        );
        assert!(
            exported_default.contains("mod:default"),
            "export default function missing mod:default: {exported_default:?}"
        );
        assert!(
            !plain.contains("mod:export"),
            "plain function should not carry mod:export: {plain:?}"
        );
        assert_ne!(
            plain, exported_default,
            "plain and export-default functions must have different fingerprint sets"
        );
    }

    /// Parses `source` and returns all candidate-root declarations in source order.
    fn all_candidates(source: &str) -> Vec<CandidateRoot> {
        let allocator = Allocator::default();
        let source_type = SourceType::from_path("probe.ts").expect("known extension");
        let ret = Parser::new(&allocator, source, source_type).parse();
        assert!(!ret.panicked, "parser panicked on probe source");
        let mut visitor = NormalizerVisitor::new();
        visitor.visit_program(&ret.program);
        visitor.into_candidates()
    }

    mod properties {
        use super::*;
        use proptest::prelude::*;

        /// A known-good identifier base plus digits: always a valid,
        /// non-reserved name regardless of the numeric suffix.
        fn identifier() -> impl Strategy<Value = String> {
            let bases = prop::sample::select(vec![
                "foo", "bar", "baz", "item", "value", "node", "acc", "tmp",
            ]);
            (bases, 0u32..9999).prop_map(|(base, n)| format!("{base}{n}"))
        }

        proptest! {
            /// Jaccard similarity is symmetric: score(a, b) == score(b, a).
            #[test]
            fn jaccard_is_symmetric(a in identifier(), b in identifier(), c in identifier(), d in identifier()) {
                let left = fingerprints(&format!(
                    "function {a}({b}: number): number {{ return {b} + 1; }}"
                ));
                let right = fingerprints(&format!(
                    "function {c}({d}: number): number {{ return {d} + 2; }}"
                ));
                let ab = jaccard(&left, &right);
                let ba = jaccard(&right, &left);
                prop_assert!((ab - ba).abs() < 1e-12);
            }

            /// Fingerprint sets are invariant under identifier renaming: two
            /// structurally identical functions with different names and
            /// parameters produce the same fingerprint set.
            #[test]
            fn fingerprints_invariant_under_renaming(
                fn1 in identifier(),
                p1 in identifier(),
                fn2 in identifier(),
                p2 in identifier(),
            ) {
                let body = |f: &str, p: &str| {
                    format!(
                        "function {f}({p}: number[]): number[] {{\n  const result: number[] = [];\n  for (const value of {p}) {{\n    if (value > 0) {{\n      result.push(value + 1);\n    }}\n  }}\n  return result;\n}}"
                    )
                };
                let first = fingerprints(&body(&fn1, &p1));
                let second = fingerprints(&body(&fn2, &p2));
                prop_assert_eq!(first, second);
            }

            /// Fingerprint sets are invariant under literal value changes: two
            /// functions with identical structure but different string, number,
            /// and boolean literal values produce the same fingerprint set.
            /// Removing the StringLiteral/NumericLiteral/BooleanLiteral drop
            /// arms from `is_dropped` would break this property.
            #[test]
            fn fingerprints_invariant_under_literal_value_changes(
                fn1 in identifier(),
                fn2 in identifier(),
                p1 in identifier(),
                p2 in identifier(),
            ) {
                // Two functions: same structure, different string/number/bool literals.
                let first = fingerprints(&format!(
                    "function {fn1}({p1}: boolean): string {{\n  const limit = 42;\n  const label = \"alpha\";\n  if ({p1}) {{\n    return label + limit;\n  }}\n  return \"beta\";\n}}"
                ));
                let second = fingerprints(&format!(
                    "function {fn2}({p2}: boolean): string {{\n  const limit = 99;\n  const label = \"gamma\";\n  if ({p2}) {{\n    return label + limit;\n  }}\n  return \"delta\";\n}}"
                ));
                prop_assert_eq!(first, second);
            }

            /// Operator markers survive identifier renaming: two functions with
            /// the same operator but different names both carry the marker, and
            /// their fingerprint sets are equal. Removing the BinaryExpression
            /// arm from `markers_for` would break this property (the marker
            /// would disappear and the sets would stop matching this assertion).
            #[test]
            fn operator_markers_survive_renaming(
                fn1 in identifier(),
                p1 in identifier(),
                fn2 in identifier(),
                p2 in identifier(),
            ) {
                let src1 = format!(
                    "function {fn1}({p1}: number): number {{ return {p1} * 2; }}"
                );
                let src2 = format!(
                    "function {fn2}({p2}: number): number {{ return {p2} * 2; }}"
                );
                let fps1 = fingerprints(&src1);
                let fps2 = fingerprints(&src2);
                // The operator marker must be present in both.
                prop_assert!(fps1.contains("op:Multiplication"), "fps1 missing marker: {fps1:?}");
                prop_assert!(fps2.contains("op:Multiplication"), "fps2 missing marker: {fps2:?}");
                // Structurally identical (only names differ), so sets must match.
                prop_assert_eq!(fps1, fps2);
            }

            /// Modifier markers survive identifier renaming: a class with a
            /// `public static readonly` property produces the same fingerprint
            /// set regardless of the class or property name. Removing the
            /// property_markers accessibility arm would break this property.
            #[test]
            fn modifier_markers_survive_renaming(
                cls1 in identifier(),
                prop1 in identifier(),
                cls2 in identifier(),
                prop2 in identifier(),
            ) {
                let src1 = format!(
                    "class {cls1} {{\n  public static readonly {prop1}: number = 0;\n}}"
                );
                let src2 = format!(
                    "class {cls2} {{\n  public static readonly {prop2}: number = 0;\n}}"
                );
                let fps1 = fingerprints(&src1);
                let fps2 = fingerprints(&src2);
                prop_assert!(fps1.contains("mod:public"), "fps1 missing mod:public: {fps1:?}");
                prop_assert!(fps1.contains("mod:static"), "fps1 missing mod:static: {fps1:?}");
                prop_assert!(fps1.contains("mod:readonly"), "fps1 missing mod:readonly: {fps1:?}");
                prop_assert_eq!(fps1, fps2);
            }

            /// Marker sort canonicalization: a class property with multiple
            /// modifiers produces the same fingerprint set regardless of the
            /// source modifier order. TypeScript permits `public static readonly`
            /// and `static public readonly` as equivalent; the normalizer's
            /// `frame.markers.sort()` in `leave_node` must produce the same
            /// canonical child order from both. Removing that sort would break
            /// this property because the S-expression serialization would differ.
            #[test]
            fn marker_sort_order_is_canonical(
                cls1 in identifier(),
                prop1 in identifier(),
                cls2 in identifier(),
                prop2 in identifier(),
            ) {
                // TypeScript accepts modifiers in either source order.
                let src_a = format!(
                    "class {cls1} {{\n  public static readonly {prop1}: number = 0;\n}}"
                );
                let src_b = format!(
                    "class {cls2} {{\n  static public readonly {prop2}: number = 0;\n}}"
                );
                // Both express the same modifier set; fingerprints must be equal.
                prop_assert_eq!(fingerprints(&src_a), fingerprints(&src_b));
            }

            /// Normalization is deterministic: calling `fingerprints` twice on
            /// the same source string produces the same set. A hash-order
            /// dependency or mutable global state would break this property.
            #[test]
            fn normalization_is_deterministic(fn1 in identifier(), p1 in identifier()) {
                let src = format!(
                    "function {fn1}({p1}: number[]): number[] {{\n  const result: number[] = [];\n  for (const value of {p1}) {{\n    if (value > 0) {{\n      result.push(value + 1);\n    }}\n  }}\n  return result;\n}}"
                );
                let first = fingerprints(&src);
                let second = fingerprints(&src);
                prop_assert_eq!(first, second);
            }

            /// Jaccard similarity is bounded in [0.0, 1.0] for all inputs, and
            /// the similarity of a non-empty fingerprint set with itself is 1.0
            /// (reflexivity). A bug in the union-count formula that produced a
            /// value < intersection would break the upper bound; an empty-union
            /// mis-handling would break reflexivity.
            #[test]
            fn jaccard_is_bounded_and_reflexive(
                fn1 in identifier(),
                p1 in identifier(),
                fn2 in identifier(),
                p2 in identifier(),
            ) {
                let left = fingerprints(&format!(
                    "function {fn1}({p1}: number[]): number[] {{\n  const result: number[] = [];\n  for (const value of {p1}) {{\n    result.push(value + 1);\n  }}\n  return result;\n}}"
                ));
                let right = fingerprints(&format!(
                    "function {fn2}({p2}: number[]): number[] {{\n  const out: number[] = [];\n  for (const item of {p2}) {{\n    out.push(item * 2);\n  }}\n  return out;\n}}"
                ));
                let score = jaccard(&left, &right);
                prop_assert!(
                    (0.0..=1.0).contains(&score),
                    "score {score} out of [0,1]"
                );
                // Reflexivity: a non-empty set compared with itself scores 1.0.
                prop_assert!(!left.is_empty(), "fingerprint set was unexpectedly empty");
                let self_score = jaccard(&left, &left);
                prop_assert!(
                    (self_score - 1.0).abs() < 1e-12,
                    "self-similarity {self_score} != 1.0"
                );
            }

            /// Candidate-root collection is stable: parsing the same source
            /// twice produces the same number of roots with the same span
            /// boundaries and identical fingerprint sets in the same order.
            /// A mutable global or non-deterministic ordering in the visitor
            /// would break this property.
            #[test]
            fn candidate_roots_are_stable_across_runs(
                fn1 in identifier(),
                p1 in identifier(),
                fn2 in identifier(),
                p2 in identifier(),
            ) {
                // Two top-level function declarations to test multi-root ordering.
                let src = format!(
                    "function {fn1}({p1}: number): number {{\n  return {p1} + 1;\n}}\nfunction {fn2}({p2}: number): number {{\n  return {p2} * 2;\n}}"
                );
                let run_a = all_candidates(&src);
                let run_b = all_candidates(&src);
                prop_assert_eq!(run_a.len(), run_b.len(), "candidate count differs");
                for (a, b) in run_a.iter().zip(run_b.iter()) {
                    prop_assert_eq!(a.start, b.start, "span start differs");
                    prop_assert_eq!(a.end, b.end, "span end differs");
                    prop_assert_eq!(
                        &a.fingerprints_str,
                        &b.fingerprints_str,
                        "fingerprint set differs for candidate at start={}",
                        a.start
                    );
                }
            }
        }
    }
}
