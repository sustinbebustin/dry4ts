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
/// normalized tree. The finder turns each into an `Entry`.
pub struct CandidateRoot {
    pub start: u32,
    pub end: u32,
    pub node: NormalizedNode,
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
            vec![format!("op:{}", update_operator_name(expr.operator))]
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
            self.candidates.push(CandidateRoot {
                start: frame.span_start,
                end: frame.span_end,
                node: node.clone(),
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

    /// Parses `source` and normalizes its first candidate-root declaration.
    fn normalize_first_candidate(source: &str) -> NormalizedNode {
        let allocator = Allocator::default();
        let source_type = SourceType::from_path("probe.ts").expect("known extension");
        let ret = Parser::new(&allocator, source, source_type).parse();
        assert!(!ret.panicked, "parser panicked on probe source");
        let mut visitor = NormalizerVisitor::new();
        visitor.visit_program(&ret.program);
        let candidates = visitor.into_candidates();
        candidates
            .into_iter()
            .next()
            .map(|c| c.node)
            .expect("no candidate-root declaration found in probe source")
    }

    fn fingerprints(source: &str) -> HashSet<String> {
        normalize_first_candidate(source).fingerprints()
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
        let node = normalize_first_candidate("export function f(a: number): number { return -a; }");
        let fps = node.fingerprints();
        assert!(fps.contains("mod:export"));
        assert!(fps.contains("op:UnaryNegation"));
        assert!(node.node_count() > 0);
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
        }
    }
}
