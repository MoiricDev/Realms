import Std

set_option warningAsError true

namespace Realms

structure PublishRequest where
  id : Nat
  parent : Option Nat
  narrative : String
  assertions : List Nat
  deriving DecidableEq, Repr

structure Ledger where
  head : Option Nat
  editions : List PublishRequest

inductive Decision where
  | published | replayed | conflict | invalid
  deriving DecidableEq, Repr

def lookup (history : List PublishRequest) (id : Nat) : Option PublishRequest :=
  history.find? (fun entry => entry.id == id)

/-- One Monograph in a serializable transaction. The caller validates reference
    existence and input limits before setting `admissible`. -/
def publish (ledger : Ledger) (request : PublishRequest) (admissible : Bool) :
    Decision × Ledger :=
  match lookup ledger.editions request.id with
  | some earlier =>
      if earlier = request then (.replayed, ledger) else (.conflict, ledger)
  | none =>
      if ledger.head ≠ request.parent then (.conflict, ledger)
      else if !admissible then (.invalid, ledger)
      else (.published, ⟨some request.id, ledger.editions ++ [request]⟩)

theorem published_with_ordered_references (ledger : Ledger) (request : PublishRequest)
    (fresh : lookup ledger.editions request.id = none) (parent : ledger.head = request.parent) :
    publish ledger request true =
      (.published, ⟨some request.id, ledger.editions ++ [request]⟩) := by
  simp [publish, fresh, parent]

theorem stale_parent_conflicts (ledger : Ledger) (request : PublishRequest)
    (fresh : lookup ledger.editions request.id = none) (stale : ledger.head ≠ request.parent)
    (admissible : Bool) :
    publish ledger request admissible = (.conflict, ledger) := by
  simp [publish, fresh, stale]

theorem replay_preserves_head (ledger : Ledger) (request : PublishRequest)
    (stored : lookup ledger.editions request.id = some request) (admissible : Bool) :
    publish ledger request admissible = (.replayed, ledger) := by
  simp [publish, stored]

theorem reused_id_conflicts (ledger : Ledger) (request original : PublishRequest)
    (stored : lookup ledger.editions request.id = some original)
    (different : original ≠ request) (admissible : Bool) :
    publish ledger request admissible = (.conflict, ledger) := by
  simp [publish, stored, different]

theorem invalid_references_preserve_ledger (ledger : Ledger) (request : PublishRequest)
    (fresh : lookup ledger.editions request.id = none) (parent : ledger.head = request.parent) :
    publish ledger request false = (.invalid, ledger) := by
  simp [publish, fresh, parent]

theorem earlier_edition_remains_readable (ledger : Ledger) (request earlier : PublishRequest)
    (stored : lookup ledger.editions earlier.id = some earlier) (admissible : Bool) :
    lookup (publish ledger request admissible).2.editions earlier.id = some earlier := by
  have extended :
      lookup (ledger.editions ++ [request]) earlier.id = some earlier := by
    unfold lookup at stored ⊢
    simp [List.find?_append, stored]
  cases found : lookup ledger.editions request.id with
  | some original =>
      by_cases same : original = request <;> simp [publish, found, same, stored]
  | none =>
      by_cases stale : ledger.head ≠ request.parent <;>
        cases admissible <;> simp [publish, found, stale, stored, extended]

def after (cursor : Nat) (ordinals : List Nat) : List Nat :=
  ordinals.filter (fun ordinal => decide (cursor < ordinal))

/-- When a page ends at cursor, strict keyset filtering drops exactly the
    consumed prefix, even when excluded edges leave gaps between ordinals. -/
theorem strict_cursor_returns_exact_suffix (consumed remaining : List Nat) (cursor : Nat)
    (ordered : (consumed ++ cursor :: remaining).Pairwise (· < ·)) :
    after cursor (consumed ++ cursor :: remaining) = remaining := by
  have prefixBefore : ∀ x ∈ consumed, x < cursor := by
    rw [List.pairwise_append] at ordered
    exact fun x hx => ordered.2.2 x hx cursor (by simp)
  have cursorBefore : ∀ x ∈ remaining, cursor < x := by
    rw [List.pairwise_append] at ordered
    exact (List.pairwise_cons.mp ordered.2.1).1
  have excludePrefix : after cursor consumed = [] := by
    apply List.filter_eq_nil_iff.mpr
    intro x hx
    simp [Nat.not_lt_of_ge (Nat.le_of_lt (prefixBefore x hx))]
  have includeSuffix : after cursor remaining = remaining := by
    apply List.filter_eq_self.mpr
    intro x hx
    simp [cursorBefore x hx]
  unfold after at *
  simp [List.filter_append, excludePrefix, includeSuffix]

#print axioms earlier_edition_remains_readable
#print axioms strict_cursor_returns_exact_suffix

/-- Split-custody visibility lattice: Private is the default; Public is explicitly promoted. -/
inductive Visibility where
  | priv
  | pub
  deriving DecidableEq, Repr

/-- A record of visibility `u` may cite a target of visibility `v` iff Public never cites Private. -/
def canCite (source target : Visibility) : Bool :=
  match source, target with
  | .priv, _ => true
  | .pub, .pub => true
  | .pub, .priv => false

structure AssertionVis where
  vis : Visibility
  subjectVis : Visibility
  objectVis : Option Visibility
  evidenceVis : List Visibility
  deriving DecidableEq, Repr

/-- An assertion respects the visibility lattice iff all referenced entities and evidence are citable. -/
def assertionVisAdmissible (a : AssertionVis) : Bool :=
  canCite a.vis a.subjectVis &&
  (match a.objectVis with | some v => canCite a.vis v | none => true) &&
  a.evidenceVis.all (canCite a.vis)

/-- An edition respects the visibility lattice iff every selected assertion is itself admissible
    and citable by the edition's visibility. -/
def editionVisAdmissible (edVis : Visibility) (selected : List AssertionVis) : Bool :=
  selected.all (fun a => canCite edVis a.vis && assertionVisAdmissible a)

/-- Publish with split-custody visibility enforcement: any inadmissible reference or
    Public -> Private citation yields `.invalid` and leaves the ledger unchanged. -/
def publishWithVisibility (ledger : Ledger) (request : PublishRequest) (edVis : Visibility)
    (selected : List AssertionVis) (refsValid : Bool) : Decision × Ledger :=
  publish ledger request (refsValid && editionVisAdmissible edVis selected)

theorem public_citing_private_assertion_is_invalid (ledger : Ledger) (request : PublishRequest)
    (selected : List AssertionVis) (privA : AssertionVis)
    (fresh : lookup ledger.editions request.id = none)
    (parent : ledger.head = request.parent)
    (hMem : privA ∈ selected) (hPriv : privA.vis = .priv) (refsValid : Bool) :
    publishWithVisibility ledger request .pub selected refsValid = (.invalid, ledger) := by
  have hNotAll : editionVisAdmissible .pub selected = false := by
    unfold editionVisAdmissible
    rw [List.all_eq_false]
    exact ⟨privA, hMem, by simp [canCite, hPriv]⟩
  simp [publishWithVisibility, publish, fresh, parent, hNotAll]

theorem public_assertion_citing_private_entity_inadmissible (a : AssertionVis)
    (hPub : a.vis = .pub) (hSubPriv : a.subjectVis = .priv) :
    assertionVisAdmissible a = false := by
  simp [assertionVisAdmissible, canCite, hPub, hSubPriv]

theorem public_assertion_citing_private_evidence_inadmissible (a : AssertionVis)
    (hPub : a.vis = .pub) (hEvPriv : Visibility.priv ∈ a.evidenceVis) :
    assertionVisAdmissible a = false := by
  have hAllFalse : a.evidenceVis.all (canCite a.vis) = false := by
    rw [List.all_eq_false]
    exact ⟨.priv, hEvPriv, by simp [canCite, hPub]⟩
  simp [assertionVisAdmissible, hAllFalse]

theorem private_edition_may_cite_mixed (ledger : Ledger) (request : PublishRequest)
    (selected : List AssertionVis)
    (fresh : lookup ledger.editions request.id = none)
    (parent : ledger.head = request.parent)
    (hEach : ∀ a ∈ selected, assertionVisAdmissible a = true) :
    publishWithVisibility ledger request .priv selected true =
      (.published, ⟨some request.id, ledger.editions ++ [request]⟩) := by
  have hAll : editionVisAdmissible .priv selected = true := by
    unfold editionVisAdmissible
    rw [List.all_eq_true]
    intro a ha
    simp [canCite, hEach a ha]
  simp [publishWithVisibility, publish, fresh, parent, hAll]

theorem public_edition_with_public_closure_publishes (ledger : Ledger) (request : PublishRequest)
    (selected : List AssertionVis)
    (fresh : lookup ledger.editions request.id = none)
    (parent : ledger.head = request.parent)
    (hAllPub : ∀ a ∈ selected, a.vis = .pub ∧ assertionVisAdmissible a = true) :
    publishWithVisibility ledger request .pub selected true =
      (.published, ⟨some request.id, ledger.editions ++ [request]⟩) := by
  have hAll : editionVisAdmissible .pub selected = true := by
    unfold editionVisAdmissible
    rw [List.all_eq_true]
    intro a ha
    rcases hAllPub a ha with ⟨hvis, hadm⟩
    simp [canCite, hvis, hadm]
  simp [publishWithVisibility, publish, fresh, parent, hAll]

#print axioms public_citing_private_assertion_is_invalid
#print axioms public_assertion_citing_private_entity_inadmissible
#print axioms public_assertion_citing_private_evidence_inadmissible
#print axioms private_edition_may_cite_mixed
#print axioms public_edition_with_public_closure_publishes

end Realms
