"""TKS Python SDK stubs (typed signatures). GENERATED from spec/schemas by spec/tools/gen_spec.py.

Every method takes ONE request object and returns ONE result object; errors raise TksError(error: Error).
Mutating methods require request["idempotency_key"]; a replay returns the original result (receipt.replayed).
Workspace.open is the only constructor that touches configuration (no environment variables, no globals).
"""
from typing import Any, Literal, NotRequired, Optional, Protocol, TypedDict, Union

OperationId = str
WorkItemKind = Literal["categorize_document", "extract_chunk", "review_chunk", "extract_relations", "extract_links", "lookup", "clarify_group", "derive"]
EntityType = Literal["Person", "Team", "Service", "Project", "Concept"]
Backend = Literal["sqlite", "postgres"]
Slug = str
DocFlag = Literal["possible_hr", "sensitive", "draft", "generated"]
Confidence = float
SourceKind = Literal["people_directory", "org_tree", "wiki", "tracker", "glossary", "other"]
SourceTransport = Literal["queue", "file", "exec", "module", "llm"]
LookupOp = Literal["resolve", "scope", "define", "describe"]
Trust = Literal["authoritative", "advisory", "weak"]
SendContext = Literal["none", "surface_only", "quote"]
IdempotencyKey = str
ClientKind = Literal["human", "agent", "script", "system"]
WorkspaceId = str
Timestamp = str
AuditId = str
VerifyCheck = Literal["ids_rehash", "event_replay", "foreign_keys", "orphan_rows", "invariants", "storage_version"]
Count = int
Cursor = str
ExportId = str
Sha256 = str
DocId = str
Fidelity = Literal["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"]
CategoryType = Literal["meeting_notes", "email_thread", "ticket", "design_doc", "plan_or_schedule", "status_report", "chat", "contract", "log_or_alert", "other"]
IsoDate = str
DocAge = Literal["recent", "old", "unknown"]
DocState = Literal["active", "deleted"]
MediaType = Literal["text/plain", "text/markdown", "text/html"]
DocStage = Literal["unplanned", "categorized", "extracted", "reviewed", "reconciled"]
EntityId = str
Surface = str
ProvenanceActorKind = Literal["human", "auto", "source", "derived"]
DecisionBasis = Literal["human_stated", "source_record", "agent_suggestion", "rule_match", "derivation"]
ChunkId = str
Quote = str
DecisionId = str
DecisionState = Literal["active", "reverted", "contradicted"]
ClaimKey = str
FactId = str
SlotKey = str
Predicate = Literal["uses", "owns", "reports_to", "member_of", "status", "target_date", "replaces", "part_of", "depends_on", "related_to"]
AssertionMode = Literal["FORWARD_DECISION", "OBSERVATION", "BACKGROUND_RESTATEMENT", "HEDGED", "CONDITIONAL", "RETRACTION"]
TimeResolution = Literal["EXPLICIT_DATE", "RELATIVE_RESOLVED", "DEFAULTED_TO_OBSERVED", "UNKNOWN"]
FactFlag = Literal["derived", "date_precision:month", "date_precision:quarter", "date_precision:half", "date_precision:period", "date_precision:year"]
DateConfidence = Literal["high", "medium", "low"]
DateDirection = Literal["past", "future", "unknown"]
DatePrecision = Literal["day", "month", "quarter", "half", "period", "year"]
CommitmentId = str
StagedFactId = str
TypeGuess = Literal["Person", "Team", "Service", "Project", "Concept", "unknown"]
StagedStatus = Literal["open", "promoted", "rejected"]
StagedReason = Literal["unresolved_endpoint", "type_conflict", "date_unresolved", "held"]
StagedFlag = Literal["surface_composed", "rephrased_to_dodge_type", "derived", "date_unresolved", "stale_context", "later_closure_possible", "date_precision:month", "date_precision:quarter", "date_precision:half", "date_precision:period", "date_precision:year", "pass:relations", "pass:links"]
RecordKind = Literal["action", "decision", "blocker", "milestone", "event", "risk"]
ShortText = str
RecordStatus = Literal["open", "done", "blocked", "planned", "hedged"]
CommitmentFlag = Literal["owner_unverified", "owner_inferred_author", "owner_tbd", "owner_composite", "due_resolved_postpass", "due_period", "status_later_entry", "review_corrected"]
OwnerFixedBy = Literal["layout"]
ProjectBasis = Literal["subject", "own", "lead_in", "section", "document", "body"]
TermId = str
TermKind = Literal["person", "team", "service", "project", "concept", "place", "date_term", "unknown"]
DefinitionForm = Literal["explicit", "inferred"]
AuditType = Literal["workspace_created", "workspace_migrated", "document_put", "document_deleted", "document_flagged", "work_item_planned", "work_item_leased", "work_item_submitted", "work_item_rejected", "work_item_released", "work_item_reopened", "lease_expired", "reconcile_run", "decision_applied", "decision_reverted", "claim_dismissed", "claim_restored", "entity_created", "entity_retyped", "auto_run", "source_lookup", "source_answer", "export", "import"]
WorkItemId = str
ErrorCode = str
JsonPointer = str
ChunkKind = Literal["prose", "list", "table", "message", "quote", "heading", "meta"]
LayoutKind = Literal["trailing_metadata", "owner_column_table", "owner_first_list", "heading_owner_sections"]
ChunkLabel = str
Limit = int
WorkItemState = Literal["pending", "blocked", "leased", "submitted", "needs_attention", "cancelled", "superseded"]
LookupRequestId = str
ScopeKind = Literal["org_of", "team_of", "group", "project", "custom"]
ClarificationGroupId = str
LeaseId = str
StepToken = str
GuideVersion = str
ResponseId = str
DocSelector = Any
QueryMatch = Literal["entity", "alias", "surface", "likely_variant", "possible_variant", "quote"]
Band = Literal["likely_variant", "possible_variant", "new_concept"]
ValueRole = Literal["current", "superseded", "contested", "evidence", "unconfirmed", "retraction"]
ValueFlag = Literal["surface_composed", "rephrased_to_dodge_type", "derived", "date_unresolved", "stale_context", "later_closure_possible", "date_precision:month", "date_precision:quarter", "date_precision:half", "date_precision:period", "date_precision:year", "pass:relations", "pass:links", "unconfirmed"]
GroupKind = Literal["any", "person", "service", "project", "team", "concept", "unknown", "commitment", "all"]
ReviewKind = Literal["clarification_group", "contested_slot", "type_conflict", "auto_review", "stale_decision", "held_fact"]
AutoState = Literal["auto", "confirmed", "reverted", "auto_contradicted", "contradicted"]
StaleReason = Literal["alias_added_elsewhere", "entity_retyped", "surface_gone", "source_changed", "evidence_contradicted"]
Attributes = Any
RegistryEventId = str

class WorkspaceCapabilitiesRequest(TypedDict):
    pass

class ResponseSchemaRef(TypedDict):
    id: str
    version: int

class CapabilitiesWorkItemKindsItem(TypedDict):
    kind: WorkItemKind
    template_id: str
    template_version: int
    response_schema: ResponseSchemaRef

class PredicateRuleV1(TypedDict):
    id: Literal["uses"]
    subject_types: list[Literal["Service", "Project", "Team"]]
    object_types: list[Literal["Service", "Concept"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[str]

class PredicateRuleV2(TypedDict):
    id: Literal["owns"]
    subject_types: list[Literal["Person", "Team", "Service"]]
    object_types: list[Literal["Service", "Project"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[Literal["region"]]

class PredicateRuleV3(TypedDict):
    id: Literal["reports_to"]
    subject_types: list[Literal["Person", "Team"]]
    object_types: list[Literal["Person", "Team"]]
    object_kind: Literal["entity"]
    cardinality: Literal["single"]
    recency_first: Literal[false]
    qualifiers: list[str]

class PredicateRuleV4(TypedDict):
    id: Literal["member_of"]
    subject_types: list[Literal["Person", "Team"]]
    object_types: list[Literal["Project", "Team"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[str]

class PredicateRuleV5(TypedDict):
    id: Literal["status"]
    subject_types: list[Literal["Person", "Team", "Service", "Project", "Concept"]]
    object_types: list[EntityType]
    object_kind: Literal["value"]
    cardinality: Literal["single"]
    recency_first: Literal[true]
    qualifiers: list[str]

class PredicateRuleV6(TypedDict):
    id: Literal["target_date"]
    subject_types: list[Literal["Person", "Team", "Service", "Project", "Concept"]]
    object_types: list[EntityType]
    object_kind: Literal["value"]
    cardinality: Literal["single"]
    recency_first: Literal[true]
    qualifiers: list[Literal["milestone"]]

class PredicateRuleV7(TypedDict):
    id: Literal["replaces"]
    subject_types: list[Literal["Team", "Service", "Project", "Concept"]]
    object_types: list[Literal["Team", "Service", "Project", "Concept"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[str]

class PredicateRuleV8(TypedDict):
    id: Literal["part_of"]
    subject_types: list[Literal["Team", "Service", "Project", "Concept"]]
    object_types: list[Literal["Team", "Service", "Project", "Concept"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[str]

class PredicateRuleV9(TypedDict):
    id: Literal["depends_on"]
    subject_types: list[Literal["Team", "Service", "Project", "Concept"]]
    object_types: list[Literal["Team", "Service", "Project", "Concept"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[str]

class PredicateRuleV10(TypedDict):
    id: Literal["related_to"]
    subject_types: list[Literal["Person", "Team", "Service", "Project", "Concept"]]
    object_types: list[Literal["Person", "Team", "Service", "Project", "Concept"]]
    object_kind: Literal["entity"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    qualifiers: list[str]

PredicateRule = Union[PredicateRuleV1, PredicateRuleV2, PredicateRuleV3, PredicateRuleV4, PredicateRuleV5, PredicateRuleV6, PredicateRuleV7, PredicateRuleV8, PredicateRuleV9, PredicateRuleV10]

class CapabilitiesLimits(TypedDict):
    max_request_bytes: int
    max_response_bytes: int
    max_text_bytes: int
    max_lease_seconds: int
    max_page_size: int

class Capabilities(TypedDict):
    spec_version: str
    supported_majors: list[int]
    storage_schema_version: int
    ontology_version: int
    operations: list[OperationId]
    work_item_kinds: list[CapabilitiesWorkItemKindsItem]
    predicates: list[PredicateRule]
    limits: CapabilitiesLimits
    backends: list[Backend]

class WorkspaceLocationV1(TypedDict):
    backend: Literal["sqlite"]
    path: str

class WorkspaceLocationV2(TypedDict):
    backend: Literal["postgres"]
    url_ref: Slug

WorkspaceLocation = Union[WorkspaceLocationV1, WorkspaceLocationV2]

class WorkspacePoliciesPrivacy(TypedDict):
    blocked_flags: list[DocFlag]
    max_context_chars: int
    keep_text: bool

class WorkspacePoliciesAutoPromotion(TypedDict):
    enabled: bool
    min_confidence_alias: Confidence
    min_confidence_entity: Confidence
    min_agreeing_documents: int
    consult_sources: bool
    max_source_groups: Optional[int]

class WorkspacePoliciesLease(TypedDict):
    default_seconds: int
    max_attempts: int
    independent_review: bool

class WorkspacePoliciesRetention(TypedDict):
    keep_responses_days: int
    idempotency_days: int

class SourceConfigPrivacy(TypedDict):
    send_context: SendContext
    allow_flags_exclude: list[DocFlag]
    max_context_chars: int

class SourceConfig(TypedDict):
    name: Slug
    kind: SourceKind
    transport: SourceTransport
    ops: list[LookupOp]
    trust: Trust
    ttl_seconds: int
    enabled: bool
    privacy: SourceConfigPrivacy

class WorkspacePolicies(TypedDict):
    privacy: WorkspacePoliciesPrivacy
    auto_promotion: WorkspacePoliciesAutoPromotion
    derive: bool
    agent_answers: Literal["queue_for_human", "allow", "deny"]
    lease: WorkspacePoliciesLease
    retention: WorkspacePoliciesRetention
    sources: list[SourceConfig]

class ActorRef(TypedDict):
    kind: ClientKind
    id: str
    on_behalf_of: Optional[str]

class WorkspaceCreateRequest(TypedDict):
    name: str
    location: WorkspaceLocation
    policies: NotRequired[WorkspacePolicies]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class Workspace(TypedDict):
    workspace_id: WorkspaceId
    name: str
    location: WorkspaceLocation
    policies: WorkspacePolicies
    spec_version: str
    storage_schema_version: int
    ontology_version: int
    created_at: Timestamp
    read_only: bool

class Receipt(TypedDict):
    idempotency_key: IdempotencyKey
    replayed: bool
    audit_id: AuditId
    at: Timestamp

class WorkspaceCreateResult(TypedDict):
    workspace: Workspace
    receipt: Receipt

class WorkspaceOpenRequest(TypedDict):
    location: WorkspaceLocation
    read_only: NotRequired[bool]

class WorkspaceOpenResult(TypedDict):
    workspace: Workspace
    capabilities: Capabilities

class WorkspaceMigrateRequest(TypedDict):
    dry_run: bool
    target_schema_version: NotRequired[int]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class WorkspaceMigrateResultStepsItem(TypedDict):
    version: int
    description: str
    applied: bool

class WorkspaceMigrateResult(TypedDict):
    from_version: int
    to_version: int
    applied: bool
    backup_ref: Optional[str]
    steps: list[WorkspaceMigrateResultStepsItem]
    receipt: Receipt

class WorkspaceVerifyRequest(TypedDict):
    checks: NotRequired[list[VerifyCheck]]

class WorkspaceVerifyResultChecksItem(TypedDict):
    name: VerifyCheck
    status: Literal["pass", "fail", "warn"]
    count: Count
    detail: Optional[str]

class WorkspaceVerifyResult(TypedDict):
    ok: bool
    checks: list[WorkspaceVerifyResultChecksItem]

class WorkspaceExportRequest(TypedDict):
    scope: Literal["all", "registry", "facts", "documents"]
    include_text: NotRequired[bool]
    limit: NotRequired[int]
    cursor: NotRequired[Cursor]

class ExportRecordWorkspace(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["workspace"]
    record: Workspace

class Document(TypedDict):
    doc_id: DocId
    external_key: str
    fidelity: Fidelity
    category_type: Optional[CategoryType]
    date: IsoDate
    created: Optional[IsoDate]
    modified: Optional[IsoDate]
    edit_dates: list[IsoDate]
    age: DocAge
    flags: list[DocFlag]
    state: DocState
    revision: int
    content_sha256: Sha256
    byte_length: int
    title: Optional[str]
    media_type: MediaType
    chunk_count: Count
    stage: DocStage
    ingested_at: Timestamp
    updated_at: Timestamp

class ExportRecordDocument(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["document"]
    record: Document
    text: Optional[str]

class ExternalRef(TypedDict):
    entity_id: EntityId
    source: Slug
    ext_id: str
    url: Optional[str]
    as_of: Optional[Timestamp]
    fetched_at: Timestamp
    name: Optional[str]
    attributes: dict[str, Any]

class Evidence(TypedDict):
    kind: Literal["quote", "source_record", "rule_match", "decision"]
    doc_id: Optional[DocId]
    chunk_id: Optional[ChunkId]
    quote: Optional[Quote]
    span: Optional[list[int]]
    source: Optional[Slug]
    ext_id: Optional[str]
    url: Optional[str]
    pattern: Optional[str]

class Provenance(TypedDict):
    actor_kind: ProvenanceActorKind
    actor_id: Optional[str]
    basis: DecisionBasis
    rule: Optional[str]
    confidence: Optional[Confidence]
    evidence: list[Evidence]
    decided_at: Timestamp
    reversible: bool
    reverted_by: Optional[DecisionId]

class Entity(TypedDict):
    entity_id: EntityId
    type: EntityType
    name: str
    aliases: list[Surface]
    definition: Optional[str]
    external_refs: list[ExternalRef]
    created_by: Provenance
    created_at: Timestamp
    updated_at: Timestamp

class ExportRecordEntity(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["entity"]
    record: Entity

class DecisionEffects(TypedDict):
    aliases_added: list[Surface]
    entity_created: Optional[EntityId]
    facts_promoted: Count
    commitments_bound: Count
    documents_to_requeue: list[DocId]

class DecisionAlias(TypedDict):
    decision_id: DecisionId
    action: Literal["alias"]
    state: DecisionState
    surfaces: list[Surface]
    entity_id: EntityId
    provenance: Provenance
    effects: DecisionEffects

class DecisionNewEntity(TypedDict):
    decision_id: DecisionId
    action: Literal["new_entity"]
    state: DecisionState
    surfaces: list[Surface]
    entity_id: EntityId
    entity_type: EntityType
    definition: Optional[str]
    provenance: Provenance
    effects: DecisionEffects

class DecisionNoise(TypedDict):
    decision_id: DecisionId
    action: Literal["noise"]
    state: DecisionState
    surfaces: list[Surface]
    provenance: Provenance
    effects: DecisionEffects

class DecisionMerge(TypedDict):
    decision_id: DecisionId
    action: Literal["merge"]
    state: DecisionState
    surfaces: list[Surface]
    provenance: Provenance
    effects: DecisionEffects

class DecisionRetype(TypedDict):
    decision_id: DecisionId
    action: Literal["retype"]
    state: DecisionState
    entity_id: EntityId
    old_type: EntityType
    new_type: EntityType
    provenance: Provenance
    effects: DecisionEffects

class DecisionConfirm(TypedDict):
    decision_id: DecisionId
    action: Literal["confirm"]
    state: DecisionState
    confirms: DecisionId
    provenance: Provenance
    effects: DecisionEffects

class DecisionDismissClaim(TypedDict):
    decision_id: DecisionId
    action: Literal["dismiss_claim"]
    state: DecisionState
    claim_key: ClaimKey
    reason: str
    provenance: Provenance
    effects: DecisionEffects

class DecisionRestoreClaim(TypedDict):
    decision_id: DecisionId
    action: Literal["restore_claim"]
    state: DecisionState
    claim_key: ClaimKey
    restores: DecisionId
    provenance: Provenance
    effects: DecisionEffects

class DecisionRevert(TypedDict):
    decision_id: DecisionId
    action: Literal["revert"]
    state: DecisionState
    reverts: DecisionId
    reason: str
    provenance: Provenance
    effects: DecisionEffects

Decision = Union[DecisionAlias, DecisionNewEntity, DecisionNoise, DecisionMerge, DecisionRetype, DecisionConfirm, DecisionDismissClaim, DecisionRestoreClaim, DecisionRevert]

class ExportRecordDecision(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["decision"]
    record: Decision

class Qualifiers(TypedDict):
    region: NotRequired[str]
    milestone: NotRequired[str]

class FactObjectEntity(TypedDict):
    kind: Literal["entity"]
    entity_id: EntityId

class FactObjectValue(TypedDict):
    kind: Literal["value"]
    text: str

class FactObjectDate(TypedDict):
    kind: Literal["date"]
    iso: IsoDate

FactObject = Union[FactObjectEntity, FactObjectValue, FactObjectDate]

class DateInfo(TypedDict):
    iso: Optional[IsoDate]
    confidence: DateConfidence
    basis: str
    direction: Optional[DateDirection]
    direction_source: Literal["extractor", "cue", "none"]
    raw: Optional[str]
    llm_iso: Optional[IsoDate]
    end: Optional[IsoDate]
    precision: DatePrecision
    period: Optional[str]
    time_resolution: Optional[str]
    relative_rule: NotRequired[str]
    anchor: NotRequired[IsoDate]

class DeriveBasis(TypedDict):
    rule: str
    rule_version: int
    extractor: str
    derived_from: list[CommitmentId]

class StatedOn(TypedDict):
    iso: IsoDate
    start: IsoDate
    end: IsoDate
    precision: Literal["day", "month", "period", "quarter", "half", "year", "before"]
    confidence: DateConfidence
    basis: Literal["when_column", "leading_date", "as_of", "change_verb", "value_dated_in_document", "replaced_in_sentence"]
    raw: str
    reported_on: IsoDate
    extracted_valid_from: Optional[IsoDate]

class DateBasis(TypedDict):
    valid_from: Optional[DateInfo]
    object: Optional[DateInfo]
    derive: Optional[DeriveBasis]
    stated_on: NotRequired[StatedOn]

class LooseLink(TypedDict):
    surface: Surface
    entity_id: EntityId
    confidence: Confidence

class Fact(TypedDict):
    fact_id: FactId
    claim_key: ClaimKey
    slot_key: SlotKey
    subject: EntityId
    predicate: Predicate
    qualifiers: Qualifiers
    object: FactObject
    valid_from: Optional[IsoDate]
    valid_to: Optional[IsoDate]
    observed_at: IsoDate
    ingested_at: Timestamp
    assertion_mode: AssertionMode
    time_resolution: TimeResolution
    fidelity: Fidelity
    doc_id: DocId
    revision: int
    spans: list[Quote]
    extractor: str
    ontology_version: int
    flags: list[FactFlag]
    supersedes: str
    date_basis: Optional[DateBasis]
    date_confidence: Optional[DateConfidence]
    derived_from: Optional[list[CommitmentId]]
    dismissed: bool
    loose_links: list[LooseLink]

class ExportRecordFact(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["fact"]
    record: Fact

class Endpoint(TypedDict):
    surface: Surface
    entity_id: Optional[EntityId]
    type_guess: TypeGuess

class ObjectRefEntity(TypedDict):
    kind: Literal["entity"]
    surface: Surface
    entity_id: Optional[EntityId]
    type_guess: TypeGuess

class ObjectRefValue(TypedDict):
    kind: Literal["value"]
    text: str

class ObjectRefDate(TypedDict):
    kind: Literal["date"]
    iso: Optional[IsoDate]
    raw: Optional[str]

ObjectRef = Union[ObjectRefEntity, ObjectRefValue, ObjectRefDate]

class StagedFact(TypedDict):
    staged_fact_id: StagedFactId
    claim_key: ClaimKey
    slot_key: str
    predicate: Predicate
    qualifiers: Qualifiers
    subject: Endpoint
    object: ObjectRef
    valid_from: Optional[IsoDate]
    observed_at: IsoDate
    ingested_at: Timestamp
    assertion_mode: AssertionMode
    time_resolution: TimeResolution
    fidelity: Fidelity
    doc_id: DocId
    revision: int
    quote: Quote
    extractor: str
    supersedes: str
    date_basis: Optional[DateBasis]
    date_confidence: Optional[DateConfidence]
    status: StagedStatus
    reason: StagedReason
    reason_detail: Optional[str]
    flags: list[StagedFlag]
    queue_only: bool
    promoted_fact_id: Optional[FactId]

class ExportRecordStagedFact(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["staged_fact"]
    record: StagedFact

class OwnerProvenance(TypedDict):
    rule: Optional[str]
    item: Optional[str]
    old_owner: Optional[Surface]
    old_due: Optional[IsoDate]
    old_due_raw: Optional[str]
    owner_dropped: Optional[Surface]
    unverified_reason: Optional[str]
    owner_basis: NotRequired[Literal["correspondence_block_author"]]
    owner_rule: NotRequired[str]
    owner_rule_version: NotRequired[int]
    owner_header: NotRequired[str]
    owner_block_date: NotRequired[Optional[IsoDate]]
    owner_block_style: NotRequired[str]
    owner_block_confidence: NotRequired[float]
    owner_wording: NotRequired[str]
    due_basis: NotRequired[Optional[Literal["relative_to_block"]]]
    due_anchor_header: NotRequired[Optional[str]]
    owner_components: NotRequired[list[Surface]]

class Commitment(TypedDict):
    commitment_id: CommitmentId
    kind: RecordKind
    text: ShortText
    owner: Optional[Endpoint]
    subject: Optional[Endpoint]
    due: Optional[IsoDate]
    due_end: Optional[IsoDate]
    due_raw: Optional[str]
    due_confidence: Optional[DateConfidence]
    date_basis: Optional[DateInfo]
    status: RecordStatus
    doc_id: DocId
    revision: int
    observed_at: IsoDate
    quote: Quote
    extractor: str
    flags: list[CommitmentFlag]
    owner_fixed_by: Optional[OwnerFixedBy]
    owner_provenance: Optional[OwnerProvenance]
    stated_by: NotRequired[Optional[Surface]]
    stated_at: NotRequired[Optional[IsoDate]]
    project_entity_id: NotRequired[Optional[EntityId]]
    project_basis: NotRequired[Optional[ProjectBasis]]

class ExportRecordCommitment(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["commitment"]
    record: Commitment

class TermEvidence(TypedDict):
    term_id: TermId
    term_norm: str
    surface: Surface
    kind_guess: TermKind
    definition: Optional[str]
    definition_form: DefinitionForm
    expansion: Optional[str]
    quote: Optional[Quote]
    doc_id: DocId
    chunk_id: Optional[ChunkId]

class ExportRecordTermEvidence(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["term_evidence"]
    record: TermEvidence

class ExportRecordExternalRef(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["external_ref"]
    record: ExternalRef

class AuditEventDetail(TypedDict):
    decision_id: Optional[DecisionId]
    work_item_id: Optional[WorkItemId]
    doc_id: Optional[DocId]
    entity_id: Optional[EntityId]
    fact_id: Optional[FactId]
    request_hash: Optional[Sha256]
    result_count: Optional[Count]
    cache_hit: Optional[bool]
    error_code: Optional[ErrorCode]

class AuditEvent(TypedDict):
    audit_id: AuditId
    seq: int
    at: Timestamp
    type: AuditType
    actor: Optional[ActorRef]
    operation: Optional[OperationId]
    idempotency_key: Optional[IdempotencyKey]
    summary: str
    detail: AuditEventDetail

class ExportRecordAuditEvent(TypedDict):
    seq: int
    digest: Sha256
    type: Literal["audit_event"]
    record: AuditEvent

ExportRecord = Union[ExportRecordWorkspace, ExportRecordDocument, ExportRecordEntity, ExportRecordDecision, ExportRecordFact, ExportRecordStagedFact, ExportRecordCommitment, ExportRecordTermEvidence, ExportRecordExternalRef, ExportRecordAuditEvent]

class WorkspaceExportResultManifest(TypedDict):
    records: Count
    sha256: Sha256

class WorkspaceExportResult(TypedDict):
    export_id: ExportId
    format_version: int
    records: list[ExportRecord]
    next_cursor: Optional[Cursor]
    manifest: Optional[WorkspaceExportResultManifest]

class WorkspaceImportRequest(TypedDict):
    records: list[ExportRecord]
    mode: Literal["merge", "replace_empty"]
    dry_run: bool
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class FixHint(TypedDict):
    action: Literal["replace", "remove", "add", "choose", "requote", "retry_later", "none"]
    allowed_values: Optional[list[str]]
    suggested_value: Optional[str]
    instruction: str

class ValidationIssue(TypedDict):
    path: JsonPointer
    code: ErrorCode
    severity: Literal["error", "warning"]
    message: str
    fix: FixHint

class WorkspaceImportResultRejectedItem(TypedDict):
    seq: int
    issues: list[ValidationIssue]

class WorkspaceImportResult(TypedDict):
    accepted: Count
    skipped_duplicates: Count
    rejected: list[WorkspaceImportResultRejectedItem]
    receipt: Receipt

class WorkspaceStatsRequest(TypedDict):
    pass

class StatsDocuments(TypedDict):
    active: Count
    deleted: Count

class StatsEntities(TypedDict):
    Person: Count
    Team: Count
    Service: Count
    Project: Count
    Concept: Count

class StatsFacts(TypedDict):
    confirmed: Count
    dismissed: Count

class StatsStagedFacts(TypedDict):
    open: Count
    promoted: Count
    rejected: Count

class StatsWorkItems(TypedDict):
    pending: Count
    blocked: Count
    leased: Count
    submitted: Count
    needs_attention: Count
    cancelled: Count
    superseded: Count

class Stats(TypedDict):
    documents: StatsDocuments
    chunks: Count
    entities: StatsEntities
    facts: StatsFacts
    staged_facts: StatsStagedFacts
    commitments: Count
    clarifications_open: Count
    contested_slots: Count
    work_items: StatsWorkItems
    decisions: Count
    audit_events: Count

class DocumentsPutRequest(TypedDict):
    external_key: str
    text: str
    fidelity: Fidelity
    date: IsoDate
    title: NotRequired[str]
    media_type: NotRequired[MediaType]
    created: NotRequired[IsoDate]
    modified: NotRequired[IsoDate]
    edit_dates: NotRequired[list[IsoDate]]
    flags: NotRequired[list[DocFlag]]
    revision: NotRequired[int]
    doc_id: NotRequired[DocId]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class RevisionDiffChunks(TypedDict):
    new: Count
    changed: Count
    unchanged: Count
    removed: Count
    total: Count

class RevisionDiff(TypedDict):
    revision: int
    previous_revision: Optional[int]
    unchanged: bool
    text_sha256: Sha256
    chunks: NotRequired[RevisionDiffChunks]
    state_seeded: NotRequired[bool]
    answers_reused: NotRequired[Count]
    warnings: list[Literal["anchor_date_before_previous_revision"]]

class DocumentsPutResult(TypedDict):
    document: Document
    created: bool
    revision_changed: bool
    chunks: Count
    revision_diff: NotRequired[RevisionDiff]
    receipt: Receipt

class DocumentsGetRequest(TypedDict):
    doc_id: DocId
    include_text: NotRequired[bool]
    include_chunks: NotRequired[bool]
    revision: NotRequired[int]

class ChunkRowsItem(TypedDict):
    n: int
    start: Count
    end: Count

class LayoutHint(TypedDict):
    kind: LayoutKind
    confidence: Confidence
    evidence: list[str]
    instruction: str
    span: Optional[list[Count]]

class Chunk(TypedDict):
    chunk_id: ChunkId
    doc_id: DocId
    revision: int
    index: Count
    kind: ChunkKind
    start: Count
    end: Count
    own_start: Count
    context_header: Optional[str]
    continued: bool
    rows: Optional[list[ChunkRowsItem]]
    layout_hints: list[LayoutHint]
    label: ChunkLabel

class DocumentsGetResult(TypedDict):
    document: Document
    text: Optional[str]
    chunks: Optional[list[Chunk]]
    revision: NotRequired[int]

class DocumentsRevisionsRequest(TypedDict):
    doc_id: DocId
    include_text: NotRequired[bool]

class DocumentRevisionChunks(TypedDict):
    new: Count
    changed: Count
    unchanged: Count
    total: Count

class DocumentRevision(TypedDict):
    revision: int
    text_sha256: Sha256
    raw_sha256: Sha256
    anchor_date: IsoDate
    ingested_at: Timestamp
    supersedes_revision: Optional[int]
    chars: Count
    current: bool
    chunks: NotRequired[DocumentRevisionChunks]
    text: NotRequired[Optional[str]]

class DocumentsRevisionsResult(TypedDict):
    doc_id: DocId
    external_key: str
    current_revision: int
    revisions: list[DocumentRevision]

class DocumentsDiffRequest(TypedDict):
    doc_id: str
    from_rev: NotRequired[int]
    to_rev: NotRequired[int]
    include_rows: NotRequired[bool]
    max_sections: NotRequired[int]
    offset: NotRequired[Count]

class DocumentsDiffResultOlder(TypedDict):
    revision: int
    date: Optional[IsoDate]

class DocumentsDiffResultNewer(TypedDict):
    revision: int
    date: Optional[IsoDate]

class DocumentsDiffResultTextSectionsItemChangedItem(TypedDict):
    old: str
    new: str

class DocumentsDiffResultTextSectionsItem(TypedDict):
    status: Literal["changed", "added", "removed"]
    heading: str
    old_heading: NotRequired[str]
    changed: NotRequired[list[DocumentsDiffResultTextSectionsItemChangedItem]]
    added: NotRequired[list[str]]
    removed: NotRequired[list[str]]
    lines_truncated: NotRequired[Count]

class DocumentsDiffResultTextCounts(TypedDict):
    changed: Count
    added: Count
    removed: Count
    unchanged: Count

class DocumentsDiffResultText(TypedDict):
    sections: list[DocumentsDiffResultTextSectionsItem]
    counts: DocumentsDiffResultTextCounts
    total: Count
    offset: Count
    truncated: bool

class DocumentsDiffResultRowsChangedItemOld(TypedDict):
    kind: Literal["fact", "staged", "record"]
    id: str
    subject: NotRequired[Optional[str]]
    predicate: NotRequired[str]
    object: NotRequired[Optional[str]]
    record_kind: NotRequired[Optional[str]]
    text: NotRequired[Optional[str]]
    status: NotRequired[Optional[str]]
    due: NotRequired[Optional[IsoDate]]
    owner: NotRequired[Optional[str]]
    quote: str
    revision: int

class DocumentsDiffResultRowsChangedItemNew(TypedDict):
    kind: Literal["fact", "staged", "record"]
    id: str
    subject: NotRequired[Optional[str]]
    predicate: NotRequired[str]
    object: NotRequired[Optional[str]]
    record_kind: NotRequired[Optional[str]]
    text: NotRequired[Optional[str]]
    status: NotRequired[Optional[str]]
    due: NotRequired[Optional[IsoDate]]
    owner: NotRequired[Optional[str]]
    quote: str
    revision: int

class DocumentsDiffResultRowsChangedItem(TypedDict):
    old: DocumentsDiffResultRowsChangedItemOld
    new: DocumentsDiffResultRowsChangedItemNew

class DocumentsDiffResultRowsAddedItem(TypedDict):
    kind: Literal["fact", "staged", "record"]
    id: str
    subject: NotRequired[Optional[str]]
    predicate: NotRequired[str]
    object: NotRequired[Optional[str]]
    record_kind: NotRequired[Optional[str]]
    text: NotRequired[Optional[str]]
    status: NotRequired[Optional[str]]
    due: NotRequired[Optional[IsoDate]]
    owner: NotRequired[Optional[str]]
    quote: str
    revision: int

class DocumentsDiffResultRowsWithdrawnItem(TypedDict):
    kind: Literal["fact", "staged", "record"]
    id: str
    subject: NotRequired[Optional[str]]
    predicate: NotRequired[str]
    object: NotRequired[Optional[str]]
    record_kind: NotRequired[Optional[str]]
    text: NotRequired[Optional[str]]
    status: NotRequired[Optional[str]]
    due: NotRequired[Optional[IsoDate]]
    owner: NotRequired[Optional[str]]
    quote: str
    revision: int

class DocumentsDiffResultRowsCounts(TypedDict):
    changed: Count
    added: Count
    withdrawn: Count

class DocumentsDiffResultRows(TypedDict):
    changed: list[DocumentsDiffResultRowsChangedItem]
    added: list[DocumentsDiffResultRowsAddedItem]
    withdrawn: list[DocumentsDiffResultRowsWithdrawnItem]
    counts: DocumentsDiffResultRowsCounts
    truncated: bool

class DocumentsDiffResult(TypedDict):
    doc_id: str
    external_key: str
    current_revision: int
    older: DocumentsDiffResultOlder
    newer: DocumentsDiffResultNewer
    text: DocumentsDiffResultText
    rows: NotRequired[DocumentsDiffResultRows]

class DocumentsListRequest(TypedDict):
    state: NotRequired[DocState]
    fidelity: NotRequired[Fidelity]
    flags_any: NotRequired[list[DocFlag]]
    age: NotRequired[DocAge]
    category_type: NotRequired[CategoryType]
    date_from: NotRequired[IsoDate]
    date_to: NotRequired[IsoDate]
    limit: NotRequired[Limit]
    cursor: NotRequired[Cursor]
    title: NotRequired[str]
    kind: NotRequired[Any]
    source_type: NotRequired[Any]
    possible_hr: NotRequired[bool]
    with_rows: NotRequired[bool]
    offset: NotRequired[Count]

class ManifestEntryCounts(TypedDict):
    facts: Count
    staged: Count
    commitments: Count

class ManifestEntry(TypedDict):
    doc_id: DocId
    external_key: str
    fidelity: Fidelity
    category_type: Optional[CategoryType]
    date: IsoDate
    created: Optional[IsoDate]
    modified: Optional[IsoDate]
    edit_dates: list[IsoDate]
    age: DocAge
    flags: list[DocFlag]
    state: DocState
    revision: int
    content_sha256: Sha256
    byte_length: int
    title: NotRequired[Optional[str]]
    source_type: NotRequired[Optional[str]]
    possible_hr: NotRequired[bool]
    date_basis: NotRequired[Optional[str]]
    commitments_stated_by: NotRequired[Count]
    counts: NotRequired[ManifestEntryCounts]

class DocumentsListResult(TypedDict):
    items: list[ManifestEntry]
    next_cursor: Optional[Cursor]
    total: Count
    limit_applied: NotRequired[Limit]
    offset: NotRequired[Count]
    truncated: NotRequired[bool]

class DocumentsDeleteRequest(TypedDict):
    doc_id: DocId
    reason: str
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class DocumentsDeleteResult(TypedDict):
    document: Document
    facts_hidden: Count
    work_items_cancelled: Count
    receipt: Receipt

class DocumentsFlagRequest(TypedDict):
    doc_id: DocId
    add: NotRequired[list[DocFlag]]
    remove: NotRequired[list[DocFlag]]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class DocumentsFlagResult(TypedDict):
    document: Document
    receipt: Receipt

class TasksPlanRequest(TypedDict):
    doc_ids: NotRequired[list[DocId]]
    kinds: NotRequired[list[WorkItemKind]]
    priority: NotRequired[int]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksPlanResultByKind(TypedDict):
    categorize_document: Count
    extract_chunk: Count
    review_chunk: Count
    extract_relations: Count
    extract_links: Count
    lookup: Count
    clarify_group: Count
    derive: Count

class TasksPlanResult(TypedDict):
    created: Count
    existing: Count
    by_kind: TasksPlanResultByKind
    work_item_ids: list[WorkItemId]
    receipt: Receipt

class TasksGetRequest(TypedDict):
    work_item_id: WorkItemId
    include_prompt: NotRequired[bool]

class WorkItemInputsCategorizeDocument(TypedDict):
    kind: Literal["categorize_document"]
    doc_id: DocId
    revision: int
    chunk_labels: list[ChunkLabel]

class WorkItemInputsExtractChunk(TypedDict):
    kind: Literal["extract_chunk"]
    doc_id: DocId
    revision: int
    chunk_id: ChunkId
    chunk_label: ChunkLabel

class WorkItemInputsReviewChunk(TypedDict):
    kind: Literal["review_chunk"]
    doc_id: DocId
    revision: int
    chunk_id: ChunkId
    chunk_label: ChunkLabel
    extracted_by: Optional[str]

class WorkItemInputsExtractRelations(TypedDict):
    kind: Literal["extract_relations"]
    doc_id: DocId
    revision: int
    chunk_id: ChunkId
    chunk_label: ChunkLabel

class WorkItemInputsExtractLinks(TypedDict):
    kind: Literal["extract_links"]
    doc_id: DocId
    revision: int
    chunk_id: ChunkId
    chunk_label: ChunkLabel
    sentences: list[str]

class LookupRequestResolveQueryContext(TypedDict):
    quote: NotRequired[str]
    doc: NotRequired[str]
    scope: NotRequired[str]

class LookupRequestResolveQuery(TypedDict):
    surface: Surface
    type_guess: NotRequired[TypeGuess]
    context: NotRequired[LookupRequestResolveQueryContext]

class LookupRequestResolve(TypedDict):
    v: Literal[1]
    op: Literal["resolve"]
    query: LookupRequestResolveQuery

class LookupRequestScopeScope(TypedDict):
    kind: ScopeKind
    anchor: str
    depth: NotRequired[int]
    name: NotRequired[str]

class LookupRequestScope(TypedDict):
    v: Literal[1]
    op: Literal["scope"]
    scope: LookupRequestScopeScope

class LookupRequestDefineContext(TypedDict):
    quote: NotRequired[str]
    doc: NotRequired[str]
    scope: NotRequired[str]

class LookupRequestDefine(TypedDict):
    v: Literal[1]
    op: Literal["define"]
    term: str
    context: NotRequired[LookupRequestDefineContext]

class LookupRequestDescribe(TypedDict):
    v: Literal[1]
    op: Literal["describe"]
    id: str

LookupRequest = Union[LookupRequestResolve, LookupRequestScope, LookupRequestDefine, LookupRequestDescribe]

class WorkItemInputsLookup(TypedDict):
    kind: Literal["lookup"]
    source: Slug
    request_id: LookupRequestId
    request: LookupRequest

class WorkItemInputsClarifyGroup(TypedDict):
    kind: Literal["clarify_group"]
    group_id: ClarificationGroupId
    surfaces: list[Surface]

class WorkItemInputsDerive(TypedDict):
    kind: Literal["derive"]
    doc_id: DocId
    revision: int
    commitment_ids: list[CommitmentId]

WorkItemInputs = Union[WorkItemInputsCategorizeDocument, WorkItemInputsExtractChunk, WorkItemInputsReviewChunk, WorkItemInputsExtractRelations, WorkItemInputsExtractLinks, WorkItemInputsLookup, WorkItemInputsClarifyGroup, WorkItemInputsDerive]

class Prompt(TypedDict):
    text: str
    chars: Count
    estimated_tokens: Count
    untrusted_spans: list[list[Count]]

class Lease(TypedDict):
    lease_id: LeaseId
    work_item_id: WorkItemId
    worker_id: str
    acquired_at: Timestamp
    expires_at: Timestamp
    heartbeat_at: Optional[Timestamp]
    extensions: Count

class WorkItemAnswered(TypedDict):
    answered_at: Timestamp
    guide_version: Optional[GuideVersion]
    guide_held: bool
    worker_id: Optional[str]

class WorkItem(TypedDict):
    work_item_id: WorkItemId
    kind: WorkItemKind
    state: WorkItemState
    template_id: str
    template_version: int
    response_schema: ResponseSchemaRef
    inputs: WorkItemInputs
    prompt: Optional[Prompt]
    priority: int
    attempts: Count
    max_attempts: int
    depends_on: list[WorkItemId]
    doc_id: Optional[DocId]
    created_at: Timestamp
    lease: Optional[Lease]
    state_digest: Sha256
    step_token: StepToken
    guide_version: Optional[GuideVersion]
    guide_changed: bool
    answered: Optional[WorkItemAnswered]

class TasksGetResult(TypedDict):
    work_item: WorkItem

class WorkerRef(TypedDict):
    id: str
    kind: Literal["agent", "script", "human"]
    model: Optional[str]

class TasksNextRequest(TypedDict):
    worker: WorkerRef
    kinds: NotRequired[list[WorkItemKind]]
    doc_id: NotRequired[DocId]
    doc_ids: NotRequired[list[DocId]]
    exclude_doc_ids: NotRequired[list[DocId]]
    reclaim_own: NotRequired[bool]
    max_items: NotRequired[int]
    lease_seconds: NotRequired[int]
    guide_version: NotRequired[GuideVersion]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksNextResultWaitingItem(TypedDict):
    doc_id: DocId
    reason: Literal["blocked_by_dependencies", "all_leased"]

class TasksNextResult(TypedDict):
    items: list[WorkItem]
    empty_reason: Optional[Literal["nothing_pending", "blocked_by_dependencies", "all_leased"]]
    waiting: NotRequired[list[TasksNextResultWaitingItem]]
    receipt: Receipt

class TasksHeartbeatRequest(TypedDict):
    work_item_id: WorkItemId
    lease_id: LeaseId
    extend_seconds: NotRequired[int]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksHeartbeatResult(TypedDict):
    lease: Lease
    receipt: Receipt

ModelAnswer = dict[str, Any]  # open by design: a model's answer is validated by the core against the schema the work item names

class TasksSubmitRequest(TypedDict):
    work_item_id: WorkItemId
    lease_id: LeaseId
    response: ModelAnswer
    step_token: NotRequired[StepToken]
    guide_version: NotRequired[GuideVersion]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class SubmitEffects(TypedDict):
    facts_stored: Count
    facts_staged: Count
    records_stored: Count
    entities_proposed: Count
    terms_recorded: Count
    clarifications_opened: Count
    owners_unverified: Count

class SubmitResult(TypedDict):
    work_item_id: WorkItemId
    accepted: bool
    state: WorkItemState
    attempts_used: Count
    attempts_left: Count
    issues: list[ValidationIssue]
    warnings: list[ValidationIssue]
    effects: Optional[SubmitEffects]
    next_work_item_ids: list[WorkItemId]
    receipt: Receipt

class TasksReleaseRequest(TypedDict):
    work_item_id: WorkItemId
    lease_id: LeaseId
    reason: Literal["cannot_do", "too_large", "privacy_block", "error", "cancelled_by_user"]
    note: NotRequired[str]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksReleaseResult(TypedDict):
    work_item_id: WorkItemId
    state: WorkItemState
    attempts: Count
    receipt: Receipt

class TasksRedoRequest(TypedDict):
    work_item_id: WorkItemId
    reason: str
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksRedoResult(TypedDict):
    work_item_id: WorkItemId
    state: WorkItemState
    moved_response_id: ResponseId
    dependents: list[WorkItemId]
    reconcile_stale: bool
    step_token: StepToken
    receipt: Receipt

class TasksStaleGuideRequest(TypedDict):
    min_version: NotRequired[GuideVersion]

class TasksStaleGuideResultDocumentsItemVersionsItem(TypedDict):
    guide_version: GuideVersion
    steps: Count

class TasksStaleGuideResultDocumentsItemOlderItem(TypedDict):
    guide_version: GuideVersion
    steps: Count

class TasksStaleGuideResultDocumentsItem(TypedDict):
    doc_id: DocId
    versions: list[TasksStaleGuideResultDocumentsItemVersionsItem]
    older: list[TasksStaleGuideResultDocumentsItemOlderItem]
    unrecorded: Count

class TasksStaleGuideResult(TypedDict):
    current_version: GuideVersion
    documents: list[TasksStaleGuideResultDocumentsItem]

class TasksRequeueRequest(TypedDict):
    work_item_id: WorkItemId
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksRequeueResult(TypedDict):
    work_item_id: WorkItemId
    state: WorkItemState
    attempts: Count
    receipt: Receipt

class TasksStatusRequest(TypedDict):
    doc_id: NotRequired[DocId]
    doc_ids: NotRequired[list[DocId]]

class TasksStatusResultDocumentsItem(TypedDict):
    doc_id: DocId
    stage: DocStage
    chunks_total: Count
    extract_done: Count
    review_done: Count
    relations_total: NotRequired[Count]
    relations_done: NotRequired[Count]
    pending: Count
    leased: Count
    needs_attention: Count
    reconcile_stale: bool
    reopened: Count

class TasksStatusResultAttentionItem(TypedDict):
    work_item_id: WorkItemId
    kind: WorkItemKind
    reason: str

class TasksStatusResult(TypedDict):
    documents: list[TasksStatusResultDocumentsItem]
    attention: list[TasksStatusResultAttentionItem]

class TasksReconcileRequest(TypedDict):
    doc_ids: NotRequired[list[DocId]]
    derive: NotRequired[bool]
    auto_promote: NotRequired[bool]
    dry_run: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class TasksReconcileResult(TypedDict):
    documents_reconciled: Count
    facts_stored: Count
    facts_staged: Count
    records_stored: Count
    records_merged: Count
    derived_facts: Count
    clarifications_opened: Count
    owners_unverified: Count
    owners_fixed_by_layout: Count
    auto_decisions: list[DecisionId]
    issues: list[ValidationIssue]
    receipt: Receipt

class QueryRequest(TypedDict):
    text: str
    predicate: NotRequired[Predicate]
    doc_id: NotRequired[DocId]
    as_of: NotRequired[IsoDate]
    doc: NotRequired[DocSelector]
    include: NotRequired[Any]
    include_unconfirmed: NotRequired[bool]
    include_weak: NotRequired[bool]
    limit: NotRequired[Limit]
    cursor: NotRequired[Cursor]
    compact: NotRequired[bool]
    include_history: NotRequired[bool]

class EntitySummary(TypedDict):
    entity_id: EntityId
    type: EntityType
    name: str
    definition: Optional[str]

class QueryEntity(TypedDict):
    entity: EntitySummary
    how: Literal["id", "name", "alias", "first_name", "likely_variant", "possible_variant"]
    score: Confidence
    reasons: list[str]
    provenance_note: Optional[str]

class FactRow(TypedDict):
    row_id: str
    confirmed: bool
    claim_key: ClaimKey
    slot_key: str
    subject: Endpoint
    predicate: Predicate
    qualifiers: Qualifiers
    object: ObjectRef
    valid_from: Optional[IsoDate]
    observed_at: IsoDate
    assertion_mode: AssertionMode
    time_resolution: TimeResolution
    fidelity: Fidelity
    doc_id: DocId
    quote: Optional[Quote]
    quote_truncated: NotRequired[bool]
    staged_status: Optional[StagedStatus]
    reason: Optional[StagedReason]
    reason_detail: Optional[str]
    flags: list[StagedFlag]
    date_confidence: Optional[DateConfidence]
    match: QueryMatch
    match_score: Confidence
    match_reasons: list[str]
    matched_entity: Optional[EntityId]
    matched_surface: Optional[Surface]
    loose_links: list[LooseLink]
    provenance_note: Optional[str]
    object_display: Optional[str]
    doc_title: NotRequired[Optional[str]]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_kind: NotRequired[Optional[str]]
    revision: NotRequired[int]
    older_revision: NotRequired[bool]
    withdrawn_in_revision: NotRequired[int]

class Suggestion(TypedDict):
    entity_id: EntityId
    score: Confidence
    band: Band
    reasons: list[str]

class CommitmentRow(TypedDict):
    commitment_id: CommitmentId
    kind: RecordKind
    text: ShortText
    owner: Optional[Endpoint]
    subject: Optional[Endpoint]
    due: Optional[IsoDate]
    due_end: Optional[IsoDate]
    due_raw: Optional[str]
    due_confidence: Optional[DateConfidence]
    status: RecordStatus
    doc_id: DocId
    observed_at: IsoDate
    quote: Quote
    quote_truncated: NotRequired[bool]
    revision: NotRequired[int]
    older_revision: NotRequired[bool]
    withdrawn_in_revision: NotRequired[int]
    confirmed: bool
    unresolved_endpoints: list[Literal["owner", "subject"]]
    owner_suggestion: Optional[Suggestion]
    subject_suggestion: Optional[Suggestion]
    provenance_note: Optional[str]
    flags: list[CommitmentFlag]
    owner_fixed_by: Optional[OwnerFixedBy]
    due_precision: DatePrecision
    due_display: Optional[str]
    doc_title: NotRequired[Optional[str]]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_kind: NotRequired[Optional[str]]
    score: NotRequired[float]
    stated_by: NotRequired[Optional[Surface]]
    stated_at: NotRequired[Optional[IsoDate]]
    addressee: NotRequired[str]
    project_entity_id: NotRequired[EntityId]
    project_name: NotRequired[Optional[str]]
    project_basis: NotRequired[ProjectBasis]

class QueryResultCounts(TypedDict):
    facts_confirmed: Count
    facts_unconfirmed: Count
    commitments: Count
    commitments_unconfirmed: Count

class AskWarningConflictingEvidenceItem(TypedDict):
    object: str
    mode: AssertionMode
    valid_from: Optional[IsoDate]
    source_doc: NotRequired[Optional[DocId]]

class AskWarning(TypedDict):
    soft_contested: NotRequired[Literal[true]]
    reason: NotRequired[str]
    conflicting_evidence: NotRequired[list[AskWarningConflictingEvidenceItem]]
    only_derived: NotRequired[Literal[true]]
    only_derived_reason: NotRequired[str]

class SlotValue(TypedDict):
    value: str
    object: str
    valid_from: Optional[IsoDate]
    role: ValueRole
    confirmed: bool
    fact_id: str
    source_doc: Optional[DocId]
    doc_title: Optional[str]
    doc_date: Optional[IsoDate]
    fidelity: Fidelity
    mode: AssertionMode
    flags: list[ValueFlag]
    quote: Optional[str]
    quote_truncated: NotRequired[bool]
    who: NotRequired[str]
    qualifiers: NotRequired[Qualifiers]

class SlotGroup(TypedDict):
    slot: str
    subject: str
    subject_name: Optional[str]
    predicate: Literal["status", "target_date"]
    status: Literal["RESOLVED", "CONTESTED", "ONLY_EVIDENCE", "DECOMPOSED", "NO_EVIDENCE"]
    answer: NotRequired[str]
    warning: NotRequired[AskWarning]
    values: list[SlotValue]

class QueryResult(TypedDict):
    query: str
    entities: list[QueryEntity]
    facts: list[FactRow]
    commitments: list[CommitmentRow]
    counts: QueryResultCounts
    truncated: bool
    next_cursor: Optional[Cursor]
    slot_values: NotRequired[list[SlotGroup]]

class AskRequest(TypedDict):
    subject: str
    predicate: Predicate
    qualifiers: NotRequired[Qualifiers]
    as_of: NotRequired[IsoDate]
    via_object: NotRequired[bool]
    include_unconfirmed: NotRequired[bool]
    include_weak: NotRequired[bool]
    compact: NotRequired[bool]
    doc: NotRequired[DocSelector]
    include_history: NotRequired[bool]
    revision: NotRequired[int]

class AskResultResolvedDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultResolvedSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class SearchRowMatched(TypedDict):
    units: list[str]
    via_registry: list[str]
    via_entity: list[str]

class SearchRowCounts(TypedDict):
    facts: Count
    staged: Count
    commitments: Count

class SearchRowAlsoItem(TypedDict):
    kind: Literal["fact", "staged", "commitment", "document"]
    id: str
    doc_id: Optional[str]
    date: Optional[IsoDate]
    summary: str

class SearchRow(TypedDict):
    kind: Literal["fact", "staged", "commitment", "document"]
    id: str
    score: float
    complete: bool
    doc_id: Optional[DocId]
    doc_title: Optional[str]
    doc_date: Optional[IsoDate]
    doc_kind: Optional[str]
    date: Optional[IsoDate]
    text: str
    quote: Optional[str]
    quote_truncated: NotRequired[bool]
    revision: NotRequired[int]
    older_revision: NotRequired[bool]
    withdrawn_in_revision: NotRequired[int]
    summary: str
    confirmed: Optional[bool]
    flags: list[Literal["unconfirmed", "derived", "held", "stale", "auto", "owner_unverified", "owner_inferred_author", "owner_tbd", "owner_composite", "due_resolved_postpass", "due_period", "possible_hr"]]
    matched: SearchRowMatched
    subject: NotRequired[str]
    predicate: NotRequired[Predicate]
    object: NotRequired[str]
    record_kind: NotRequired[RecordKind]
    status: NotRequired[RecordStatus]
    due: NotRequired[Optional[IsoDate]]
    owner_entity_id: NotRequired[Optional[EntityId]]
    owner_surface: NotRequired[Optional[str]]
    stated_by: NotRequired[Optional[Surface]]
    stated_at: NotRequired[Optional[IsoDate]]
    counts: NotRequired[SearchRowCounts]
    fact_row: NotRequired[FactRow]
    commitment_row: NotRequired[CommitmentRow]
    also: NotRequired[list[SearchRowAlsoItem]]
    also_count: NotRequired[int]
    doc_ids: NotRequired[list[str]]

class AskResultResolvedHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultResolvedHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultResolvedHistoryContestedByItem]]

class AskResultResolvedRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultResolvedAnswer(TypedDict):
    entity_id: Optional[EntityId]
    text: str

class AskResultResolvedWhyShadowedItem(TypedDict):
    object: str
    until: Optional[IsoDate]

class AskResultResolvedWhy(TypedDict):
    mode: AssertionMode
    fidelity: Fidelity
    edge: bool
    source_doc: DocId
    shadowed: list[AskResultResolvedWhyShadowedItem]

class AskResultResolved(TypedDict):
    status: Literal["RESOLVED"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultResolvedDocScope]
    subject_resolution: NotRequired[AskResultResolvedSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultResolvedHistory]
    revision_scope: NotRequired[AskResultResolvedRevisionScope]
    answer: AskResultResolvedAnswer
    as_of: Optional[IsoDate]
    why: AskResultResolvedWhy
    warning: Optional[AskWarning]
    loose_match: list[LooseLink]

class AskResultContestedDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultContestedSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class AskResultContestedHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultContestedHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultContestedHistoryContestedByItem]]

class AskResultContestedRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultContestedSidesItem(TypedDict):
    object: str
    valid_from: Optional[IsoDate]
    source_doc: DocId
    claim_key: ClaimKey

class AskResultContested(TypedDict):
    status: Literal["CONTESTED"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultContestedDocScope]
    subject_resolution: NotRequired[AskResultContestedSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultContestedHistory]
    revision_scope: NotRequired[AskResultContestedRevisionScope]
    sides: list[AskResultContestedSidesItem]

class AskResultDecomposedDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultDecomposedSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class AskResultDecomposedHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultDecomposedHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultDecomposedHistoryContestedByItem]]

class AskResultDecomposedRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultDecomposedMembersItem(TypedDict):
    who: EntityId
    qualifiers: Qualifiers
    since: Optional[IsoDate]
    source_doc: DocId

class AskResultDecomposed(TypedDict):
    status: Literal["DECOMPOSED"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultDecomposedDocScope]
    subject_resolution: NotRequired[AskResultDecomposedSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultDecomposedHistory]
    revision_scope: NotRequired[AskResultDecomposedRevisionScope]
    members: list[AskResultDecomposedMembersItem]
    decomposed_into: list[SlotKey]

class AskResultSetDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultSetSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class AskResultSetHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultSetHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultSetHistoryContestedByItem]]

class AskResultSetRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultSetMembersItem(TypedDict):
    who: EntityId
    since: Optional[IsoDate]
    source_doc: DocId
    qualifiers: NotRequired[Qualifiers]

class AskResultSetRemovedItem(TypedDict):
    who: EntityId
    removed_at: Optional[IsoDate]
    qualifiers: NotRequired[Qualifiers]

class AskResultSetCorroboratedOnlyItem(TypedDict):
    who: EntityId
    mode: AssertionMode
    qualifiers: NotRequired[Qualifiers]

class AskResultSet(TypedDict):
    status: Literal["SET"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultSetDocScope]
    subject_resolution: NotRequired[AskResultSetSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultSetHistory]
    revision_scope: NotRequired[AskResultSetRevisionScope]
    members: list[AskResultSetMembersItem]
    removed: list[AskResultSetRemovedItem]
    corroborated_only: list[AskResultSetCorroboratedOnlyItem]

class AskResultOnlyEvidenceDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultOnlyEvidenceSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class AskResultOnlyEvidenceHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultOnlyEvidenceHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultOnlyEvidenceHistoryContestedByItem]]

class AskResultOnlyEvidenceRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultOnlyEvidenceEvidenceItem(TypedDict):
    object: str
    mode: AssertionMode

class AskResultOnlyEvidence(TypedDict):
    status: Literal["ONLY_EVIDENCE"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultOnlyEvidenceDocScope]
    subject_resolution: NotRequired[AskResultOnlyEvidenceSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultOnlyEvidenceHistory]
    revision_scope: NotRequired[AskResultOnlyEvidenceRevisionScope]
    evidence: list[AskResultOnlyEvidenceEvidenceItem]

class AskResultNoEvidenceDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultNoEvidenceSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class AskResultNoEvidenceHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultNoEvidenceHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultNoEvidenceHistoryContestedByItem]]

class AskResultNoEvidenceRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultNoEvidence(TypedDict):
    status: Literal["NO_EVIDENCE"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultNoEvidenceDocScope]
    subject_resolution: NotRequired[AskResultNoEvidenceSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultNoEvidenceHistory]
    revision_scope: NotRequired[AskResultNoEvidenceRevisionScope]

class AskResultAmbiguousSubjectDocScope(TypedDict):
    doc: str
    documents: list[DocId]

class AskResultAmbiguousSubjectSubjectResolution(TypedDict):
    surface: str
    entity_id: Optional[EntityId]
    name: Optional[str]
    how: Literal["id", "name", "alias", "surface_match", "first_name", "as_given", "ambiguous"]

class AskResultAmbiguousSubjectHistoryContestedByItem(TypedDict):
    value: str
    doc_id: str
    stated_on: Optional[IsoDate]

class AskResultAmbiguousSubjectHistory(TypedDict):
    current: str
    since: Optional[IsoDate]
    state: Literal["settled", "contested"]
    doc_id: str
    note: str
    contested_by: NotRequired[list[AskResultAmbiguousSubjectHistoryContestedByItem]]

class AskResultAmbiguousSubjectRevisionScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class AskResultAmbiguousSubjectCandidatesItem(TypedDict):
    entity_id: EntityId
    name: Optional[str]
    type: EntityType
    how: Literal["id", "name", "alias", "surface_match", "first_name", "likely_variant"]
    score: float
    docs: Count

class AskResultAmbiguousSubject(TypedDict):
    status: Literal["AMBIGUOUS_SUBJECT"]
    slot: str
    confirmed: bool
    unconfirmed: list[FactRow]
    note: Optional[str]
    values: NotRequired[list[SlotValue]]
    doc_scope: NotRequired[AskResultAmbiguousSubjectDocScope]
    subject_resolution: NotRequired[AskResultAmbiguousSubjectSubjectResolution]
    related_rows: NotRequired[list[SearchRow]]
    related_rows_note: NotRequired[str]
    headline: NotRequired[str]
    history: NotRequired[AskResultAmbiguousSubjectHistory]
    revision_scope: NotRequired[AskResultAmbiguousSubjectRevisionScope]
    candidates: list[AskResultAmbiguousSubjectCandidatesItem]

AskResult = Union[AskResultResolved, AskResultContested, AskResultDecomposed, AskResultSet, AskResultOnlyEvidence, AskResultNoEvidence, AskResultAmbiguousSubject]

class FactsSearchRequest(TypedDict):
    text: str
    kind: NotRequired[Any]
    since: NotRequired[IsoDate]
    until: NotRequired[IsoDate]
    doc: NotRequired[DocSelector]
    owner: NotRequired[str]
    stated_by: NotRequired[str]
    status: NotRequired[Any]
    unconfirmed: NotRequired[bool]
    predicate: NotRequired[Predicate]
    possible_hr: NotRequired[bool]
    match: NotRequired[Literal["auto", "all", "any"]]
    limit: NotRequired[Limit]
    offset: NotRequired[Count]
    detail: NotRequired[bool]
    include_weak: NotRequired[bool]
    compact: NotRequired[bool]
    include_history: NotRequired[bool]

class FactsSearchResultParsedUnitsItem(TypedDict):
    text: str
    alternatives: list[list[str]]

class FactsSearchResultParsed(TypedDict):
    units: list[FactsSearchResultParsedUnitsItem]
    excluded: list[list[str]]

class FactsSearchResultIndex(TypedDict):
    stamp: str
    rows: Count

class FactsSearchResult(TypedDict):
    query: str
    parsed: FactsSearchResultParsed
    match: Literal["auto", "all", "any"]
    relaxed: bool
    total: Count
    total_complete: Count
    limit_applied: Limit
    offset: Count
    truncated: bool
    rows: list[SearchRow]
    index: FactsSearchResultIndex
    note: NotRequired[str]
    slot_values: NotRequired[list[SlotGroup]]
    collapsed: NotRequired[int]

class FactsDescribeRequestV1(TypedDict):
    fact_id: FactId

class FactsDescribeRequestV2(TypedDict):
    claim_key: ClaimKey

class FactsDescribeRequestV3(TypedDict):
    staged_fact_id: StagedFactId

FactsDescribeRequest = Union[FactsDescribeRequestV1, FactsDescribeRequestV2, FactsDescribeRequestV3]

class ClaimSignatureV1(TypedDict):
    predicate: Literal["uses"]
    subject_type: Literal["Service", "Project", "Team"]
    object_type: Literal["Service", "Concept"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV2(TypedDict):
    predicate: Literal["owns"]
    subject_type: Literal["Person", "Team", "Service"]
    object_type: Literal["Service", "Project"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV3(TypedDict):
    predicate: Literal["reports_to"]
    subject_type: Literal["Person", "Team"]
    object_type: Literal["Person", "Team"]
    cardinality: Literal["single"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV4(TypedDict):
    predicate: Literal["member_of"]
    subject_type: Literal["Person", "Team"]
    object_type: Literal["Project", "Team"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV5(TypedDict):
    predicate: Literal["status"]
    subject_type: Literal["Person", "Team", "Service", "Project", "Concept"]
    object_type: Any
    cardinality: Literal["single"]
    recency_first: Literal[true]
    ontology_version: int

class ClaimSignatureV6(TypedDict):
    predicate: Literal["target_date"]
    subject_type: Literal["Person", "Team", "Service", "Project", "Concept"]
    object_type: Any
    cardinality: Literal["single"]
    recency_first: Literal[true]
    ontology_version: int

class ClaimSignatureV7(TypedDict):
    predicate: Literal["replaces"]
    subject_type: Literal["Team", "Service", "Project", "Concept"]
    object_type: Literal["Team", "Service", "Project", "Concept"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV8(TypedDict):
    predicate: Literal["part_of"]
    subject_type: Literal["Team", "Service", "Project", "Concept"]
    object_type: Literal["Team", "Service", "Project", "Concept"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV9(TypedDict):
    predicate: Literal["depends_on"]
    subject_type: Literal["Team", "Service", "Project", "Concept"]
    object_type: Literal["Team", "Service", "Project", "Concept"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

class ClaimSignatureV10(TypedDict):
    predicate: Literal["related_to"]
    subject_type: Literal["Person", "Team", "Service", "Project", "Concept"]
    object_type: Literal["Person", "Team", "Service", "Project", "Concept"]
    cardinality: Literal["multi"]
    recency_first: Literal[false]
    ontology_version: int

ClaimSignature = Union[ClaimSignatureV1, ClaimSignatureV2, ClaimSignatureV3, ClaimSignatureV4, ClaimSignatureV5, ClaimSignatureV6, ClaimSignatureV7, ClaimSignatureV8, ClaimSignatureV9, ClaimSignatureV10]

class FactsDescribeResultClaim(TypedDict):
    claim_key: ClaimKey
    dismissed: bool
    corroborating_fact_ids: list[FactId]
    signature: Optional[ClaimSignature]

class FactsDescribeResult(TypedDict):
    fact: Optional[Fact]
    staged_fact: Optional[StagedFact]
    claim: FactsDescribeResultClaim
    decisions: list[Decision]
    slot_values: NotRequired[Optional[SlotGroup]]

class FactsDismissRequest(TypedDict):
    claim_key: ClaimKey
    reason: str
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class FactsDismissResult(TypedDict):
    decision: Decision
    receipt: Receipt

class FactsRestoreRequest(TypedDict):
    claim_key: ClaimKey
    reason: NotRequired[str]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class FactsRestoreResult(TypedDict):
    decision: Decision
    receipt: Receipt

class FactsHistoryRequest(TypedDict):
    view: NotRequired[Literal["slot", "slips", "owners", "decisions"]]
    text: NotRequired[str]
    predicate: NotRequired[str]
    as_of: NotRequired[IsoDate]
    since: NotRequired[IsoDate]
    until: NotRequired[IsoDate]
    doc: NotRequired[DocSelector]
    revision: NotRequired[int]
    only_changed: NotRequired[bool]
    include_unconfirmed: NotRequired[bool]
    limit: NotRequired[int]
    offset: NotRequired[Count]

class FactsHistoryResultV1Subject(TypedDict):
    entity_id: Optional[str]
    name: Optional[str]
    surface: NotRequired[Optional[str]]

class FactsHistoryResultV1CurrentContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1Current(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    last_stated: Optional[IsoDate]
    last_doc_id: str
    state: Literal["settled", "contested"]
    contested_by: NotRequired[list[FactsHistoryResultV1CurrentContestedByItem]]
    mixed: NotRequired[list[str]]
    item: NotRequired[str]

class FactsHistoryResultV1EpisodesItemStatedIn(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1EpisodesItemRestatedInItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1EpisodesItemStaleRestatementsItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1EpisodesItemSupersededBy(TypedDict):
    value: str
    name: NotRequired[str]
    on: Optional[IsoDate]
    doc_id: str
    fact_id: str

class FactsHistoryResultV1EpisodesItemContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1EpisodesItem(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    until: NotRequired[Optional[IsoDate]]
    stated_in: FactsHistoryResultV1EpisodesItemStatedIn
    restated: Count
    restated_in: list[FactsHistoryResultV1EpisodesItemRestatedInItem]
    stale_restatements: NotRequired[list[FactsHistoryResultV1EpisodesItemStaleRestatementsItem]]
    superseded_by: NotRequired[FactsHistoryResultV1EpisodesItemSupersededBy]
    contested: NotRequired[bool]
    contested_by: NotRequired[list[FactsHistoryResultV1EpisodesItemContestedByItem]]
    mixed: NotRequired[list[str]]

class FactsHistoryResultV1AnnouncedItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1DocScope(TypedDict):
    doc_id: str
    revision: int
    current_revision: int
    revision_date: Optional[IsoDate]

class FactsHistoryResultV1Item(TypedDict):
    label: str
    rule: Optional[str]

class FactsHistoryResultV1ItemsItemCurrentContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1ItemsItemCurrent(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    last_stated: Optional[IsoDate]
    last_doc_id: str
    state: Literal["settled", "contested"]
    contested_by: NotRequired[list[FactsHistoryResultV1ItemsItemCurrentContestedByItem]]
    mixed: NotRequired[list[str]]
    item: NotRequired[str]

class FactsHistoryResultV1ItemsItemEpisodesItemStatedIn(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1ItemsItemEpisodesItemRestatedInItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1ItemsItemEpisodesItemStaleRestatementsItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1ItemsItemEpisodesItemSupersededBy(TypedDict):
    value: str
    name: NotRequired[str]
    on: Optional[IsoDate]
    doc_id: str
    fact_id: str

class FactsHistoryResultV1ItemsItemEpisodesItemContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1ItemsItemEpisodesItem(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    until: NotRequired[Optional[IsoDate]]
    stated_in: FactsHistoryResultV1ItemsItemEpisodesItemStatedIn
    restated: Count
    restated_in: list[FactsHistoryResultV1ItemsItemEpisodesItemRestatedInItem]
    stale_restatements: NotRequired[list[FactsHistoryResultV1ItemsItemEpisodesItemStaleRestatementsItem]]
    superseded_by: NotRequired[FactsHistoryResultV1ItemsItemEpisodesItemSupersededBy]
    contested: NotRequired[bool]
    contested_by: NotRequired[list[FactsHistoryResultV1ItemsItemEpisodesItemContestedByItem]]
    mixed: NotRequired[list[str]]

class FactsHistoryResultV1ItemsItemEvidenceItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsHistoryResultV1ItemsItem(TypedDict):
    item: str
    rule: Optional[Literal["Q", "S1", "S2", "S3", "S4", "L"]]
    current: Optional[FactsHistoryResultV1ItemsItemCurrent]
    changes: Count
    episodes: list[FactsHistoryResultV1ItemsItemEpisodesItem]
    evidence: NotRequired[list[FactsHistoryResultV1ItemsItemEvidenceItem]]

class FactsHistoryResultV1Counts(TypedDict):
    statements: Count
    changes: Count
    restated: Count
    restated_old: Count
    evidence: Count
    unconfirmed: Count
    contested: Count
    items: NotRequired[Count]

class FactsHistoryResultV1(TypedDict):
    subject: FactsHistoryResultV1Subject
    predicate: str
    as_of: Optional[IsoDate]
    current: Optional[FactsHistoryResultV1Current]
    episodes: list[FactsHistoryResultV1EpisodesItem]
    announced: NotRequired[list[FactsHistoryResultV1AnnouncedItem]]
    doc_scope: NotRequired[Optional[FactsHistoryResultV1DocScope]]
    item: NotRequired[FactsHistoryResultV1Item]
    items: NotRequired[list[FactsHistoryResultV1ItemsItem]]
    items_truncated: NotRequired[bool]
    counts: FactsHistoryResultV1Counts
    total: Count
    offset: Count
    truncated: bool

class FactsHistoryResultV2Subject(TypedDict):
    entity_id: Optional[str]
    name: Optional[str]
    surface: NotRequired[Optional[str]]

class FactsHistoryResultV2ChangesItem(TypedDict):
    subject: str
    subject_name: Optional[str]
    old: str
    new: str
    old_name: NotRequired[str]
    new_name: NotRequired[str]
    changed_on: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: Optional[str]
    quote: Optional[Quote]
    fact_id: str
    old_since: Optional[IsoDate]
    confirmed: bool
    delta_days: NotRequired[Optional[int]]
    revision: NotRequired[int]
    contested: NotRequired[bool]
    item: NotRequired[str]

class FactsHistoryResultV2Counts(TypedDict):
    subjects: Count
    later: NotRequired[Count]
    earlier: NotRequired[Count]
    days_total: NotRequired[Count]

class FactsHistoryResultV2(TypedDict):
    view: Literal["slips", "owner_history", "changes"]
    predicate: str
    subject: Optional[FactsHistoryResultV2Subject]
    since: Optional[IsoDate]
    until: Optional[IsoDate]
    as_of: Optional[IsoDate]
    changes: list[FactsHistoryResultV2ChangesItem]
    total: Count
    offset: Count
    truncated: bool
    counts: FactsHistoryResultV2Counts

class FactsHistoryResultV3Subject(TypedDict):
    entity_id: Optional[str]
    name: Optional[str]
    surface: NotRequired[Optional[str]]

class FactsHistoryResultV3DecisionsItemSupersededBy(TypedDict):
    rec_id: str
    text: Optional[str]
    on: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    basis: Literal["cue", "revision"]
    cue: NotRequired[str]
    quote: NotRequired[Optional[Quote]]

class FactsHistoryResultV3DecisionsItemSupersedesItem(TypedDict):
    rec_id: str
    text: Optional[str]
    on: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    basis: Literal["cue", "revision"]
    cue: NotRequired[str]
    quote: NotRequired[Optional[Quote]]

class FactsHistoryResultV3DecisionsItem(TypedDict):
    rec_id: str
    text: Optional[str]
    status: Optional[str]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: Optional[str]
    quote: Optional[Quote]
    subject: Optional[str]
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    state: Literal["active", "superseded"]
    superseded_by: NotRequired[FactsHistoryResultV3DecisionsItemSupersededBy]
    supersedes: NotRequired[list[FactsHistoryResultV3DecisionsItemSupersedesItem]]

class FactsHistoryResultV3Counts(TypedDict):
    superseded: Count

class FactsHistoryResultV3(TypedDict):
    view: Literal["decisions"]
    subject: Optional[FactsHistoryResultV3Subject]
    as_of: Optional[IsoDate]
    decisions: list[FactsHistoryResultV3DecisionsItem]
    total: Count
    offset: Count
    truncated: bool
    counts: FactsHistoryResultV3Counts

FactsHistoryResult = Union[FactsHistoryResultV1, FactsHistoryResultV2, FactsHistoryResultV3]

class FactsTimelineRequest(TypedDict):
    text: str
    docs: NotRequired[int]
    per_doc: NotRequired[int]
    include_unconfirmed: NotRequired[bool]
    since: NotRequired[IsoDate]
    until: NotRequired[IsoDate]
    compact: NotRequired[bool]
    as_of: NotRequired[IsoDate]
    history: NotRequired[bool]

class FactsTimelineResultEntity(TypedDict):
    entity_id: str
    name: Optional[str]

class FactsTimelineResultValuesItem(TypedDict):
    value: NotRequired[str]
    role: ValueRole
    confirmed: bool
    valid_from: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    fact_id: NotRequired[Optional[str]]
    mode: NotRequired[Optional[AssertionMode]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    predicate: NotRequired[Predicate]
    weight: NotRequired[float]
    relation: NotRequired[Literal["owns", "owned_by", "uses", "used_by", "member_of", "members", "reports_to", "reports", "replaces", "replaced_by", "part_of", "has_part", "depends_on", "needed_by", "related_to"]]
    other: NotRequired[Optional[str]]
    other_name: NotRequired[Optional[str]]
    subject: NotRequired[Optional[str]]
    qualifiers: NotRequired[Qualifiers]
    flags: NotRequired[list[str]]

class FactsTimelineResultDocumentsItemValuesItem(TypedDict):
    value: NotRequired[str]
    role: ValueRole
    confirmed: bool
    valid_from: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    fact_id: NotRequired[Optional[str]]
    mode: NotRequired[Optional[AssertionMode]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    predicate: NotRequired[Predicate]
    weight: NotRequired[float]
    relation: NotRequired[Literal["owns", "owned_by", "uses", "used_by", "member_of", "members", "reports_to", "reports", "replaces", "replaced_by", "part_of", "has_part", "depends_on", "needed_by", "related_to"]]
    other: NotRequired[Optional[str]]
    other_name: NotRequired[Optional[str]]
    subject: NotRequired[Optional[str]]
    qualifiers: NotRequired[Qualifiers]
    flags: NotRequired[list[str]]

class FactsTimelineResultDocumentsItemRecordsItem(TypedDict):
    rec_id: str
    kind: Optional[RecordKind]
    status: Optional[RecordStatus]
    text: Optional[ShortText]
    due: Optional[IsoDate]
    owner: Optional[str]
    quote: Optional[Quote]
    quote_truncated: bool
    superseded_by: NotRequired[str]

class FactsTimelineResultDocumentsItem(TypedDict):
    doc_id: str
    date: Optional[IsoDate]
    title: Optional[str]
    kind: Optional[str]
    values: list[FactsTimelineResultDocumentsItemValuesItem]
    records: list[FactsTimelineResultDocumentsItemRecordsItem]
    records_total: Count

class FactsTimelineResultCounts(TypedDict):
    documents: Count
    values: Count
    records: Count

class FactsTimelineResultHistoryTargetDateCurrentContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsTimelineResultHistoryTargetDateCurrent(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    last_stated: Optional[IsoDate]
    last_doc_id: str
    state: Literal["settled", "contested"]
    contested_by: NotRequired[list[FactsTimelineResultHistoryTargetDateCurrentContestedByItem]]
    mixed: NotRequired[list[str]]
    item: NotRequired[str]

class FactsTimelineResultHistoryTargetDateEpisodesItem(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    until: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    restated: Count
    contested: NotRequired[bool]
    stale_restatements: NotRequired[Count]
    revision: NotRequired[int]

class FactsTimelineResultHistoryTargetDate(TypedDict):
    current: Optional[FactsTimelineResultHistoryTargetDateCurrent]
    changes: Count
    episodes: list[FactsTimelineResultHistoryTargetDateEpisodesItem]
    truncated: bool

class FactsTimelineResultHistoryStatusCurrentContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsTimelineResultHistoryStatusCurrent(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    last_stated: Optional[IsoDate]
    last_doc_id: str
    state: Literal["settled", "contested"]
    contested_by: NotRequired[list[FactsTimelineResultHistoryStatusCurrentContestedByItem]]
    mixed: NotRequired[list[str]]
    item: NotRequired[str]

class FactsTimelineResultHistoryStatusEpisodesItem(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    until: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    restated: Count
    contested: NotRequired[bool]
    stale_restatements: NotRequired[Count]
    revision: NotRequired[int]

class FactsTimelineResultHistoryStatus(TypedDict):
    current: Optional[FactsTimelineResultHistoryStatusCurrent]
    changes: Count
    episodes: list[FactsTimelineResultHistoryStatusEpisodesItem]
    truncated: bool

class FactsTimelineResultHistoryOwnerCurrentContestedByItem(TypedDict):
    value: str
    name: NotRequired[str]
    values: NotRequired[list[str]]
    valid_from: Optional[IsoDate]
    stated_on: Optional[IsoDate]
    doc_id: str
    doc_title: NotRequired[Optional[str]]
    role: Optional[Literal["initial", "change", "restated", "restated_old", "evidence"]]
    fact_id: str
    confirmed: bool
    revision: NotRequired[int]
    withdrawn_in_revision: NotRequired[int]
    quote: NotRequired[Optional[Quote]]
    mode: NotRequired[AssertionMode]

class FactsTimelineResultHistoryOwnerCurrent(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    last_stated: Optional[IsoDate]
    last_doc_id: str
    state: Literal["settled", "contested"]
    contested_by: NotRequired[list[FactsTimelineResultHistoryOwnerCurrentContestedByItem]]
    mixed: NotRequired[list[str]]
    item: NotRequired[str]

class FactsTimelineResultHistoryOwnerEpisodesItem(TypedDict):
    value: str
    name: NotRequired[str]
    since: Optional[IsoDate]
    until: Optional[IsoDate]
    doc_id: str
    quote: Optional[Quote]
    restated: Count
    contested: NotRequired[bool]
    stale_restatements: NotRequired[Count]
    revision: NotRequired[int]

class FactsTimelineResultHistoryOwner(TypedDict):
    current: Optional[FactsTimelineResultHistoryOwnerCurrent]
    changes: Count
    episodes: list[FactsTimelineResultHistoryOwnerEpisodesItem]
    truncated: bool

class FactsTimelineResultHistoryDecisionsRowsItemSupersededBy(TypedDict):
    rec_id: str
    text: Optional[str]
    on: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    basis: Literal["cue", "revision"]
    cue: NotRequired[str]
    quote: NotRequired[Optional[Quote]]

class FactsTimelineResultHistoryDecisionsRowsItemSupersedesItem(TypedDict):
    rec_id: str
    text: Optional[str]
    on: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    basis: Literal["cue", "revision"]
    cue: NotRequired[str]
    quote: NotRequired[Optional[Quote]]

class FactsTimelineResultHistoryDecisionsRowsItem(TypedDict):
    rec_id: str
    text: NotRequired[str]
    stated_on: NotRequired[IsoDate]
    doc_id: NotRequired[str]
    state: NotRequired[Literal["active", "superseded"]]
    superseded_by: NotRequired[FactsTimelineResultHistoryDecisionsRowsItemSupersededBy]
    supersedes: NotRequired[list[FactsTimelineResultHistoryDecisionsRowsItemSupersedesItem]]
    revision: NotRequired[int]

class FactsTimelineResultHistoryDecisions(TypedDict):
    total: Count
    superseded: Count
    rows: list[FactsTimelineResultHistoryDecisionsRowsItem]
    truncated: bool

class FactsTimelineResultHistory(TypedDict):
    target_date: NotRequired[FactsTimelineResultHistoryTargetDate]
    status: NotRequired[FactsTimelineResultHistoryStatus]
    owner: NotRequired[FactsTimelineResultHistoryOwner]
    decisions: NotRequired[FactsTimelineResultHistoryDecisions]

class FactsTimelineResult(TypedDict):
    query: str
    entity: Optional[FactsTimelineResultEntity]
    headline: Optional[str]
    values: list[FactsTimelineResultValuesItem]
    documents: list[FactsTimelineResultDocumentsItem]
    counts: FactsTimelineResultCounts
    truncated: bool
    as_of: NotRequired[IsoDate]
    history: NotRequired[FactsTimelineResultHistory]

class CommitmentsQueryRequest(TypedDict):
    text: NotRequired[str]
    kind: NotRequired[Any]
    status: NotRequired[Any]
    owner: NotRequired[str]
    stated_by: NotRequired[str]
    subject: NotRequired[str]
    for_person: NotRequired[str]
    unresolved_owner: NotRequired[bool]
    has_owner: NotRequired[bool]
    has_due: NotRequired[bool]
    due_after: NotRequired[IsoDate]
    due_before: NotRequired[IsoDate]
    overdue: NotRequired[bool]
    as_of: NotRequired[IsoDate]
    since: NotRequired[IsoDate]
    until: NotRequired[IsoDate]
    doc_id: NotRequired[DocId]
    doc: NotRequired[DocSelector]
    include_unconfirmed: NotRequired[bool]
    include_weak: NotRequired[bool]
    order: NotRequired[Literal["observed", "due", "relevance"]]
    group_by: NotRequired[Literal["doc", "owner", "entity"]]
    with_rows: NotRequired[bool]
    limit: NotRequired[Limit]
    offset: NotRequired[Count]
    cursor: NotRequired[Cursor]
    compact: NotRequired[bool]
    include_history: NotRequired[bool]

class CommitmentsQueryResultGroupsItem(TypedDict):
    key: str
    label: str
    count: Count
    confirmed: Count
    unconfirmed: Count
    by_status: dict[str, Any]
    by_kind: dict[str, Any]
    due_min: Optional[IsoDate]
    due_max: Optional[IsoDate]
    rec_ids: list[str]

class CommitmentsQueryResultCounts(TypedDict):
    confirmed: Count
    unconfirmed: Count

class CommitmentsQueryResult(TypedDict):
    commitments: list[CommitmentRow]
    next_cursor: Optional[Cursor]
    total: Count
    groups: NotRequired[Optional[list[CommitmentsQueryResultGroupsItem]]]
    counts: NotRequired[CommitmentsQueryResultCounts]
    limit_applied: NotRequired[Limit]
    offset: NotRequired[Count]
    truncated: NotRequired[bool]
    order: NotRequired[Literal["observed", "due", "relevance"]]

class CommitmentsAsksRequest(TypedDict):
    person: NotRequired[str]
    as_of: NotRequired[IsoDate]
    include_done: NotRequired[bool]
    include_stale: NotRequired[bool]
    text: NotRequired[str]
    limit: NotRequired[Limit]

class CommitmentsAsksResultAsksItemSource(TypedDict):
    doc_id: str
    title: Optional[str]
    date: Optional[IsoDate]

class CommitmentsAsksResultAsksItem(TypedDict):
    rec_id: str
    band: Literal["overdue", "due_soon", "upcoming", "undated", "stale", "done"]
    days: Optional[int]
    status: Literal["open", "done", "blocked", "planned", "hedged"]
    text: ShortText
    quote: str
    due: Optional[IsoDate]
    due_end: Optional[IsoDate]
    due_display: Optional[str]
    due_confidence: Optional[DateConfidence]
    role: Literal["owner", "addressee"]
    asked_by: Optional[str]
    source: CommitmentsAsksResultAsksItemSource
    copies: list[str]

class CommitmentsAsksResultCounts(TypedDict):
    overdue: Count
    due_soon: Count
    upcoming: Count
    undated: Count
    stale: Count
    done: Count

class CommitmentsAsksResult(TypedDict):
    person: str
    as_of: IsoDate
    asks: list[CommitmentsAsksResultAsksItem]
    total: Count
    truncated: bool
    collapsed: Count
    counts: CommitmentsAsksResultCounts

class CommitmentsReportRequest(TypedDict):
    report: Literal["open_actions", "by_owner", "overdue", "promotion_candidates", "quality"]
    as_of: NotRequired[IsoDate]

class CommitmentsReportResultGroupsItem(TypedDict):
    key: str
    label: str
    count: Count
    commitment_ids: list[CommitmentId]

class CommitmentsReportResultQuality(TypedDict):
    records: Count
    owners_unverified: Count
    owners_fixed_by_layout: Count
    without_owner: Count
    unresolved_owner: Count

class CommitmentsReportResult(TypedDict):
    report: Literal["open_actions", "by_owner", "overdue", "promotion_candidates", "quality"]
    as_of: IsoDate
    groups: list[CommitmentsReportResultGroupsItem]
    quality: Optional[CommitmentsReportResultQuality]

class EntitiesGetRequestV1Limits(TypedDict):
    relations: NotRequired[int]
    actions: NotRequired[int]
    stale: NotRequired[int]
    decisions: NotRequired[int]
    risks: NotRequired[int]
    timeline: NotRequired[int]
    documents: NotRequired[int]
    related: NotRequired[int]
    rows_per_doc: NotRequired[int]
    bytes: NotRequired[int]

class EntitiesGetRequestV1(TypedDict):
    entity_id: EntityId
    as_of: NotRequired[IsoDate]
    include_unconfirmed: NotRequired[bool]
    compact: NotRequired[bool]
    doc: NotRequired[DocSelector]
    revision: NotRequired[int]
    limits: NotRequired[EntitiesGetRequestV1Limits]

class EntitiesGetRequestV2Limits(TypedDict):
    relations: NotRequired[int]
    actions: NotRequired[int]
    stale: NotRequired[int]
    decisions: NotRequired[int]
    risks: NotRequired[int]
    timeline: NotRequired[int]
    documents: NotRequired[int]
    related: NotRequired[int]
    rows_per_doc: NotRequired[int]
    bytes: NotRequired[int]

class EntitiesGetRequestV2(TypedDict):
    surface: Surface
    as_of: NotRequired[IsoDate]
    include_unconfirmed: NotRequired[bool]
    compact: NotRequired[bool]
    doc: NotRequired[DocSelector]
    revision: NotRequired[int]
    limits: NotRequired[EntitiesGetRequestV2Limits]

EntitiesGetRequest = Union[EntitiesGetRequestV1, EntitiesGetRequestV2]

class EntitiesGetResultFactCounts(TypedDict):
    as_subject: Count
    as_object: Count

class EntitiesGetResultResolution(TypedDict):
    surface: Optional[str]
    how: Optional[str]
    status: NotRequired[str]

class EntitiesGetResultRelationsItem(TypedDict):
    value: NotRequired[str]
    role: ValueRole
    confirmed: bool
    valid_from: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    fact_id: NotRequired[Optional[str]]
    mode: NotRequired[Optional[AssertionMode]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    predicate: NotRequired[Predicate]
    weight: NotRequired[float]
    relation: NotRequired[Literal["owns", "owned_by", "uses", "used_by", "member_of", "members", "reports_to", "reports", "replaces", "replaced_by", "part_of", "has_part", "depends_on", "needed_by", "related_to"]]
    other: NotRequired[Optional[str]]
    other_name: NotRequired[Optional[str]]
    subject: NotRequired[Optional[str]]
    qualifiers: NotRequired[Qualifiers]
    flags: NotRequired[list[str]]

class EntitiesGetResultActionsItem(TypedDict):
    rec_id: str
    kind: RecordKind
    status: RecordStatus
    text: ShortText
    due: NotRequired[Optional[IsoDate]]
    due_end: NotRequired[Optional[IsoDate]]
    due_raw: NotRequired[Optional[str]]
    owner: NotRequired[Optional[str]]
    owner_confirmed: NotRequired[Optional[bool]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    observed_at: NotRequired[Optional[str]]
    roles: list[Literal["owner", "addressee", "subject", "project", "stated_by", "mention"]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    stated_by: NotRequired[Optional[Surface]]
    addressee: NotRequired[str]

class EntitiesGetResultActionsPossiblyStaleRowsItem(TypedDict):
    rec_id: str
    kind: RecordKind
    status: RecordStatus
    text: ShortText
    due: NotRequired[Optional[IsoDate]]
    due_end: NotRequired[Optional[IsoDate]]
    due_raw: NotRequired[Optional[str]]
    owner: NotRequired[Optional[str]]
    owner_confirmed: NotRequired[Optional[bool]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    observed_at: NotRequired[Optional[str]]
    roles: list[Literal["owner", "addressee", "subject", "project", "stated_by", "mention"]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    stated_by: NotRequired[Optional[Surface]]
    addressee: NotRequired[str]

class EntitiesGetResultActionsPossiblyStale(TypedDict):
    count: Count
    rows: list[EntitiesGetResultActionsPossiblyStaleRowsItem]

class EntitiesGetResultDecisionRecordsItem(TypedDict):
    rec_id: str
    kind: RecordKind
    status: RecordStatus
    text: ShortText
    due: NotRequired[Optional[IsoDate]]
    due_end: NotRequired[Optional[IsoDate]]
    due_raw: NotRequired[Optional[str]]
    owner: NotRequired[Optional[str]]
    owner_confirmed: NotRequired[Optional[bool]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    observed_at: NotRequired[Optional[str]]
    roles: list[Literal["owner", "addressee", "subject", "project", "stated_by", "mention"]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    stated_by: NotRequired[Optional[Surface]]
    addressee: NotRequired[str]

class EntitiesGetResultRisksItem(TypedDict):
    rec_id: str
    kind: RecordKind
    status: RecordStatus
    text: ShortText
    due: NotRequired[Optional[IsoDate]]
    due_end: NotRequired[Optional[IsoDate]]
    due_raw: NotRequired[Optional[str]]
    owner: NotRequired[Optional[str]]
    owner_confirmed: NotRequired[Optional[bool]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    observed_at: NotRequired[Optional[str]]
    roles: list[Literal["owner", "addressee", "subject", "project", "stated_by", "mention"]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    stated_by: NotRequired[Optional[Surface]]
    addressee: NotRequired[str]

class EntitiesGetResultTimelineItem(TypedDict):
    value: NotRequired[str]
    role: ValueRole
    confirmed: bool
    valid_from: NotRequired[Optional[IsoDate]]
    doc_id: NotRequired[str]
    doc_date: NotRequired[Optional[IsoDate]]
    doc_title: NotRequired[Optional[str]]
    fact_id: NotRequired[Optional[str]]
    mode: NotRequired[Optional[AssertionMode]]
    quote: NotRequired[Optional[Quote]]
    quote_truncated: NotRequired[bool]
    predicate: NotRequired[Predicate]
    weight: NotRequired[float]
    relation: NotRequired[Literal["owns", "owned_by", "uses", "used_by", "member_of", "members", "reports_to", "reports", "replaces", "replaced_by", "part_of", "has_part", "depends_on", "needed_by", "related_to"]]
    other: NotRequired[Optional[str]]
    other_name: NotRequired[Optional[str]]
    subject: NotRequired[Optional[str]]
    qualifiers: NotRequired[Qualifiers]
    flags: NotRequired[list[str]]

class EntitiesGetResultDocumentsItemV1GistItem(TypedDict):
    rec_id: str
    kind: RecordKind
    status: NotRequired[RecordStatus]
    text: NotRequired[ShortText]
    due: NotRequired[IsoDate]
    owner: NotRequired[str]
    roles: NotRequired[list[str]]
    quote: NotRequired[Quote]

class EntitiesGetResultDocumentsItemV1GistFactsItem(TypedDict):
    fact_id: NotRequired[str]
    relation: NotRequired[str]
    predicate: NotRequired[Predicate]
    value: NotRequired[str]
    other: NotRequired[str]
    role: NotRequired[ValueRole]
    confirmed: NotRequired[bool]
    quote: NotRequired[Quote]

class EntitiesGetResultDocumentsItemV1(TypedDict):
    doc_id: str
    date: Optional[IsoDate]
    title: Optional[str]
    kind: Optional[str]
    possible_hr: bool
    roles: dict[str, Any]
    score: float
    records: Count
    gist: list[EntitiesGetResultDocumentsItemV1GistItem]
    gist_facts: NotRequired[list[EntitiesGetResultDocumentsItemV1GistFactsItem]]

class EntitiesGetResultDocumentsItemV2RowsItem(TypedDict):
    kind: Literal["fact", "staged", "commitment"]
    id: str
    date: Optional[IsoDate]
    confirmed: Optional[bool]
    text: NotRequired[Optional[str]]
    quote: Optional[Quote]
    quote_truncated: bool
    subject: NotRequired[Optional[str]]
    predicate: NotRequired[Predicate]
    object: NotRequired[Optional[str]]
    record_kind: NotRequired[RecordKind]
    status: NotRequired[RecordStatus]
    due: NotRequired[Optional[IsoDate]]
    owner: NotRequired[Optional[str]]
    flags: NotRequired[list[str]]
    variant: NotRequired[str]

class EntitiesGetResultDocumentsItemV2(TypedDict):
    doc_id: str
    date: Optional[IsoDate]
    title: Optional[str]
    kind: Optional[str]
    possible_hr: bool
    matches: Count
    rows: list[EntitiesGetResultDocumentsItemV2RowsItem]
    passages: NotRequired[list[str]]

class EntitiesGetResultRelatedItem(TypedDict):
    entity_id: str
    name: Optional[str]
    type: Optional[EntityType]
    docs: Count
    weight: float
    score: float
    rank: NotRequired[float]
    newest_doc: str
    newest_date: Optional[IsoDate]
    doc_ids: list[str]
    layer: Literal["co_mention"]
    fact: Literal[false]

class EntitiesGetResultCounts(TypedDict):
    relations: NotRequired[Count]
    relations_confirmed: NotRequired[Count]
    actions: NotRequired[Count]
    actions_possibly_stale: NotRequired[Count]
    decisions: NotRequired[Count]
    risks: NotRequired[Count]
    timeline: NotRequired[Count]
    documents: Count
    records: NotRequired[Count]
    related: NotRequired[Count]
    documents_literal: NotRequired[Count]
    documents_text: NotRequired[Count]
    rows: NotRequired[Count]
    rows_literal: NotRequired[Count]

class EntitiesGetResultBudget(TypedDict):
    bytes: int
    cut: list[str]

class EntitiesGetResultVariantsItem(TypedDict):
    form: str
    entity_id: str
    how: Literal["likely_variant"]
    reasons: list[str]

class EntitiesGetResultCandidatesItem(TypedDict):
    entity_id: str
    name: Optional[str]
    type: Optional[EntityType]
    how: str
    score: float
    docs: Count

class EntitiesGetResultSuggestArgs(TypedDict):
    surface: str
    action: str

class EntitiesGetResultSuggest(TypedDict):
    operation: Literal["poc.resolve_clarification"]
    args: EntitiesGetResultSuggestArgs
    cli: str
    why: str

class EntitiesGetResult(TypedDict):
    entity: Optional[Entity]
    fact_counts: NotRequired[EntitiesGetResultFactCounts]
    decisions: NotRequired[list[DecisionId]]
    resolution: NotRequired[EntitiesGetResultResolution]
    relations: NotRequired[list[EntitiesGetResultRelationsItem]]
    actions: NotRequired[list[EntitiesGetResultActionsItem]]
    actions_possibly_stale: NotRequired[EntitiesGetResultActionsPossiblyStale]
    actions_as_of: NotRequired[Optional[IsoDate]]
    decision_records: NotRequired[list[EntitiesGetResultDecisionRecordsItem]]
    risks: NotRequired[list[EntitiesGetResultRisksItem]]
    timeline: NotRequired[list[EntitiesGetResultTimelineItem]]
    documents: NotRequired[list[Union[EntitiesGetResultDocumentsItemV1, EntitiesGetResultDocumentsItemV2]]]
    related: NotRequired[list[EntitiesGetResultRelatedItem]]
    doc_titles: NotRequired[dict[str, Any]]
    counts: NotRequired[EntitiesGetResultCounts]
    truncated: NotRequired[list[Literal["relations", "actions", "decisions", "risks", "timeline", "documents", "related", "rows"]]]
    budget: NotRequired[EntitiesGetResultBudget]
    as_of: NotRequired[IsoDate]
    page: NotRequired[Literal["surface"]]
    surface: NotRequired[str]
    variants: NotRequired[list[EntitiesGetResultVariantsItem]]
    candidates: NotRequired[list[EntitiesGetResultCandidatesItem]]
    suggest: NotRequired[EntitiesGetResultSuggest]

class EntitiesSearchRequest(TypedDict):
    text: str
    types: NotRequired[list[EntityType]]
    limit: NotRequired[int]
    include_weak: NotRequired[bool]

class EntitiesSearchResult(TypedDict):
    matches: list[QueryEntity]
    query: NotRequired[str]

class EntitiesCreateRequestExternalRefsItem(TypedDict):
    source: Slug
    ext_id: str
    url: NotRequired[str]
    name: NotRequired[str]

class EntitiesCreateRequest(TypedDict):
    name: str
    type: EntityType
    slug: NotRequired[Slug]
    aliases: NotRequired[list[Surface]]
    definition: NotRequired[str]
    external_refs: NotRequired[list[EntitiesCreateRequestExternalRefsItem]]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class EntitiesCreateResult(TypedDict):
    entity: Entity
    decision: Decision
    receipt: Receipt

class EntitiesAliasRequest(TypedDict):
    entity_id: EntityId
    alias: Surface
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class Alias(TypedDict):
    entity_id: EntityId
    alias: Surface
    decision_id: Optional[DecisionId]
    created_at: Timestamp

class EntitiesAliasResult(TypedDict):
    entity: Entity
    alias: Alias
    decision: Decision
    facts_promoted: Count
    receipt: Receipt

class EntitiesRetypeRequest(TypedDict):
    entity_id: EntityId
    new_type: EntityType
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class EntitiesRetypeResult(TypedDict):
    entity: Entity
    decision: Decision
    facts_promoted: Count
    receipt: Receipt

class EntitiesMergeSuggestRequest(TypedDict):
    entity_id: NotRequired[EntityId]
    min_score: NotRequired[Confidence]
    limit: NotRequired[int]

class EntitiesMergeSuggestResultSuggestionsItem(TypedDict):
    a: EntitySummary
    b: EntitySummary
    score: Confidence
    band: Band
    reasons: list[str]

class EntitiesMergeSuggestResult(TypedDict):
    suggestions: list[EntitiesMergeSuggestResultSuggestionsItem]

class EntitiesSplitRequestEvidenceItem(TypedDict):
    doc: str
    quote: Quote

class EntitiesSplitRequest(TypedDict):
    entity_id: EntityId
    new_entity_id: EntityId
    name: str
    type: EntityType
    aliases: list[Surface]
    reason: str
    evidence: NotRequired[list[EntitiesSplitRequestEvidenceItem]]
    dry_run: NotRequired[bool]
    allow_unspecific: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class EntitiesSplitResultRebound(TypedDict):
    commitments: Count
    staged: Count

class EntitiesSplitResult(TypedDict):
    split_id: NotRequired[str]
    event: NotRequired[dict[str, Any]]
    moved: list[Surface]
    missing: NotRequired[list[Surface]]
    created: NotRequired[bool]
    rebound: EntitiesSplitResultRebound
    rebind_needed: NotRequired[bool]
    note: NotRequired[str]
    dry_run: NotRequired[bool]
    receipt: Receipt

class EntitiesAliasRemoveRequest(TypedDict):
    entity_id: EntityId
    aliases: list[Surface]
    reason: str
    dry_run: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class EntitiesAliasRemoveResultUnbound(TypedDict):
    commitments: list[list[str]]
    staged: list[list[str]]

class EntitiesAliasRemoveResult(TypedDict):
    removal_id: NotRequired[str]
    event: NotRequired[dict[str, Any]]
    removed: list[Surface]
    missing: list[Surface]
    unbound: EntitiesAliasRemoveResultUnbound
    dry_run: NotRequired[bool]
    receipt: Receipt

class ClarificationsQueueRequest(TypedDict):
    kind: NotRequired[GroupKind]
    review_kinds: NotRequired[list[ReviewKind]]
    min_docs: NotRequired[int]
    include_generic: NotRequired[bool]
    limit: NotRequired[Limit]
    cursor: NotRequired[Cursor]

class ClarificationGroupMembersItem(TypedDict):
    surface: Surface
    doc_count: Count

class ClarificationGroupImpact(TypedDict):
    facts_unblocked: Count
    commitments_unblocked: Count
    documents: Count

class ClarificationGroupExternalItem(TypedDict):
    source: Slug
    ext_id: Optional[str]
    name: Optional[str]
    state: Literal["answered", "pending", "blocked"]

class ClarificationGroup(TypedDict):
    group_id: ClarificationGroupId
    members: list[ClarificationGroupMembersItem]
    type_guess: TypeGuess
    kind: GroupKind
    impact: ClarificationGroupImpact
    suggestions: list[Suggestion]
    evidence: list[Evidence]
    definition_hint: Optional[str]
    external: list[ClarificationGroupExternalItem]
    state: Literal["open", "answered", "auto", "stale"]
    auto_decision_id: Optional[DecisionId]

class ReviewQueueItemClarificationGroup(TypedDict):
    item_id: str
    question: ShortText
    options: list[str]
    kind: Literal["clarification_group"]
    group: ClarificationGroup

class ReviewQueueItemContestedSlotSidesItem(TypedDict):
    object: str
    valid_from: Optional[IsoDate]
    doc_id: DocId
    claim_key: ClaimKey
    fact_id: FactId

class ReviewQueueItemContestedSlot(TypedDict):
    item_id: str
    question: ShortText
    options: list[str]
    kind: Literal["contested_slot"]
    slot_key: SlotKey
    predicate: Predicate
    sides: list[ReviewQueueItemContestedSlotSidesItem]

class ReviewQueueItemTypeConflict(TypedDict):
    item_id: str
    question: ShortText
    options: list[str]
    kind: Literal["type_conflict"]
    entity_id: EntityId
    entity_type: EntityType
    endpoint: Literal["subject", "object"]
    expected_types: list[EntityType]
    predicates: list[Predicate]
    fact_count: Count
    documents: Count

class ReviewQueueItemAutoReview(TypedDict):
    item_id: str
    question: ShortText
    options: list[str]
    kind: Literal["auto_review"]
    decision_id: DecisionId
    surface: Surface
    entity_id: Optional[EntityId]
    confidence: Confidence
    rule: str
    auto_state: AutoState

class ReviewQueueItemStaleDecision(TypedDict):
    item_id: str
    question: ShortText
    options: list[str]
    kind: Literal["stale_decision"]
    decision_id: DecisionId
    reason: StaleReason
    detail: str

class ReviewQueueItemHeldFact(TypedDict):
    item_id: str
    question: ShortText
    options: list[str]
    kind: Literal["held_fact"]
    staged_fact_id: StagedFactId
    flags: list[StagedFlag]
    detail: str

ReviewQueueItem = Union[ReviewQueueItemClarificationGroup, ReviewQueueItemContestedSlot, ReviewQueueItemTypeConflict, ReviewQueueItemAutoReview, ReviewQueueItemStaleDecision, ReviewQueueItemHeldFact]

class ClarificationsQueueResultTotals(TypedDict):
    clarification_groups: Count
    contested_slots: Count
    type_conflicts: Count
    auto_review: Count
    stale_decisions: Count
    held_facts: Count

class ClarificationsQueueResult(TypedDict):
    items: list[ReviewQueueItem]
    next_cursor: Optional[Cursor]
    totals: ClarificationsQueueResultTotals

class GroupAnswerAlias(TypedDict):
    action: Literal["alias"]
    entity_id: EntityId

class GroupAnswerNewEntity(TypedDict):
    action: Literal["new_entity"]
    entity_type: EntityType
    slug: NotRequired[Slug]
    name: NotRequired[str]
    definition: NotRequired[str]

class GroupAnswerNoise(TypedDict):
    action: Literal["noise"]

class GroupAnswerMerge(TypedDict):
    action: Literal["merge"]

class GroupAnswerSkip(TypedDict):
    action: Literal["skip"]

GroupAnswer = Union[GroupAnswerAlias, GroupAnswerNewEntity, GroupAnswerNoise, GroupAnswerMerge, GroupAnswerSkip]

class ClarificationsAnswerRequest(TypedDict):
    group_id: ClarificationGroupId
    answer: GroupAnswer
    basis: Literal["human_stated", "source_record", "agent_suggestion"]
    note: NotRequired[str]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class ClarificationsAnswerResult(TypedDict):
    decision: Optional[Decision]
    applied: bool
    queued_for_human: bool
    effects: DecisionEffects
    receipt: Receipt

class ClarificationsUndoRequestV1(TypedDict):
    decision_id: DecisionId
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class ClarificationsUndoRequestV2(TypedDict):
    last: int
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

ClarificationsUndoRequest = Union[ClarificationsUndoRequestV1, ClarificationsUndoRequestV2]

class ClarificationsUndoResult(TypedDict):
    reverted: list[Decision]
    entities_removed: list[EntityId]
    facts_demoted: Count
    receipt: Receipt

class ClarificationsStatsRequest(TypedDict):
    by_kind: NotRequired[bool]
    tops: NotRequired[list[int]]

class ClarificationsStatsResultPayoffItem(TypedDict):
    top: int
    facts_unblocked: Count
    commitments_unblocked: Count

class ClarificationsStatsResultByKindItem(TypedDict):
    kind: GroupKind
    groups: Count
    facts_unblocked: Count
    top20_facts_unblocked: Count

class ClarificationsStatsResult(TypedDict):
    open_groups: Count
    payoff: list[ClarificationsStatsResultPayoffItem]
    by_kind: Optional[list[ClarificationsStatsResultByKindItem]]

class ClarificationsEnrichRequest(TypedDict):
    group_ids: NotRequired[list[ClarificationGroupId]]
    limit: NotRequired[int]
    allow_cached: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class ClarificationsEnrichResult(TypedDict):
    work_item_ids: list[WorkItemId]
    served_from_cache: Count
    blocked_by_privacy: Count
    no_source: Count
    receipt: Receipt

class ClarificationsStaleRequest(TypedDict):
    limit: NotRequired[Limit]
    cursor: NotRequired[Cursor]

class ClarificationsStaleResult(TypedDict):
    items: list[ReviewQueueItem]
    next_cursor: Optional[Cursor]

class ClarificationsPackRequest(TypedDict):
    kind: NotRequired[GroupKind]
    min_docs: NotRequired[int]
    limit: NotRequired[int]
    offset: NotRequired[int]

class PackQuestionKeys(TypedDict):
    a: NotRequired[str]
    r: NotRequired[str]
    e: NotRequired[str]
    s: NotRequired[str]
    h: NotRequired[str]

class PackQuestionEffectBy(TypedDict):
    asks: NotRequired[int]
    slot: NotRequired[int]
    owner: NotRequired[int]
    page: NotRequired[int]
    query: NotRequired[int]

class PackQuestionEffectHeldBy(TypedDict):
    stale_plan: NotRequired[int]
    predicate: NotRequired[int]
    date_clause: NotRequired[int]
    item: NotRequired[int]
    mixed: NotRequired[int]
    restates: NotRequired[int]
    task_phrase: NotRequired[int]

class PackQuestionEffect(TypedDict):
    settles: int
    changes: int
    tier: NotRequired[int]
    by: NotRequired[PackQuestionEffectBy]
    confirms: NotRequired[int]
    held: NotRequired[int]
    held_by: NotRequired[PackQuestionEffectHeldBy]

class PackQuestionHeldFactsItem(TypedDict):
    fact_id: str
    subject: Optional[str]
    predicate: str
    object: Optional[str]
    reason: str
    quote: Optional[str]

class PackQuestion(TypedDict):
    id: str
    text: str
    choices: list[str]
    kind: NotRequired[Literal["entity", "commitment"]]
    payoff: NotRequired[float]
    quote: NotRequired[Optional[str]]
    keys: NotRequired[PackQuestionKeys]
    effect: NotRequired[PackQuestionEffect]
    held_facts: NotRequired[list[PackQuestionHeldFactsItem]]

class PackIndexEntryChoicesItem(TypedDict):
    label: str
    answer: str

class PackIndexEntry(TypedDict):
    id: str
    members: list[Surface]
    head: Optional[Surface]
    type_guess: Optional[str]
    choices: list[PackIndexEntryChoicesItem]

class ClarificationsPackResult(TypedDict):
    questions: list[PackQuestion]
    index: list[PackIndexEntry]

class ClarificationsApplyPackRequestAnswersItem(TypedDict):
    id: str
    choice: NotRequired[str]
    other: NotRequired[str]

class ClarificationsApplyPackRequest(TypedDict):
    index: list[PackIndexEntry]
    answers: list[ClarificationsApplyPackRequestAnswersItem]
    dry_run: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class ClarificationsApplyPackResultErrorsItem(TypedDict):
    id: str
    error: str

class ClarificationsApplyPackResult(TypedDict):
    applied: Count
    skipped: Count
    unanswered: Count
    errors: list[ClarificationsApplyPackResultErrorsItem]
    facts_promoted: Count
    owners_bound: Count
    receipt: Receipt

class AutoRunRequest(TypedDict):
    dry_run: NotRequired[bool]
    doc_ids: NotRequired[list[DocId]]
    min_confidence: NotRequired[Confidence]
    full: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class AutoRunResultSkippedItem(TypedDict):
    surface: Surface
    reason: Literal["low_confidence", "conflicting_expansion", "type_conflict", "digit_mismatch", "noise_listed", "human_answered", "reverted_before", "needs_two_documents"]

class AutoRunResult(TypedDict):
    dry_run: bool
    evaluated: Count
    decisions: list[Decision]
    skipped: list[AutoRunResultSkippedItem]
    receipt: Receipt

class AutoLogRequest(TypedDict):
    state: NotRequired[AutoState]
    limit: NotRequired[Limit]
    cursor: NotRequired[Cursor]

class AutoLogResult(TypedDict):
    decisions: list[Decision]
    next_cursor: Optional[Cursor]

class AutoReviewRequest(TypedDict):
    decision_id: DecisionId
    verdict: Literal["confirm", "leave"]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class AutoReviewResult(TypedDict):
    decision: Decision
    receipt: Receipt

class AutoRevertRequest(TypedDict):
    decision_id: DecisionId
    reason: str
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class AutoRevertResult(TypedDict):
    decision: Decision
    reverted: DecisionId
    effects: DecisionEffects
    receipt: Receipt

class SourcesListRequest(TypedDict):
    pass

class SourcesListResultSourcesItem(TypedDict):
    config: SourceConfig
    state: Literal["ok", "breaker_open", "disabled"]
    pending_requests: Count
    last_success_at: Optional[Timestamp]

class SourcesListResult(TypedDict):
    sources: list[SourcesListResultSourcesItem]

class SourcesCheckRequest(TypedDict):
    name: NotRequired[Slug]
    sample_surface: NotRequired[Surface]
    sample_flags: NotRequired[list[DocFlag]]

class SourcesLedgerSyncChecksItem(TypedDict):
    source: Slug
    config_valid: bool
    issues: list[ValidationIssue]
    privacy_preview: Optional[LookupRequest]
    blocked: bool

class SourcesLedgerSync(TypedDict):
    checks: list[SourcesLedgerSyncChecksItem]

class SourcesLookupRequest(TypedDict):
    source: NotRequired[Slug]
    request: LookupRequest
    context_doc_id: NotRequired[DocId]
    allow_cached: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class LookupResponseResolveCandidatesItem(TypedDict):
    id: str
    name: str
    type: Optional[str]
    aliases: list[str]
    attributes: Attributes
    url: Optional[str]
    as_of: Optional[str]
    quote: Optional[str]
    score: Confidence

class LookupResponseResolve(TypedDict):
    v: Literal[1]
    op: Literal["resolve"]
    candidates: list[LookupResponseResolveCandidatesItem]
    complete: bool

class LookupResponseScopeMembersItem(TypedDict):
    id: Optional[str]
    name: Optional[str]
    type: Optional[str]
    aliases: list[str]
    attributes: Attributes
    url: Optional[str]
    quote: Optional[str]

class LookupResponseScope(TypedDict):
    v: Literal[1]
    op: Literal["scope"]
    members: list[LookupResponseScopeMembersItem]
    as_of: Optional[str]
    url: Optional[str]
    quote: Optional[str]
    complete: bool

class LookupResponseDefineDefinitionsItem(TypedDict):
    text: str
    quote: Optional[str]
    url: Optional[str]
    as_of: Optional[str]
    confidence: Confidence
    kind_guess: Optional[TermKind]

class LookupResponseDefine(TypedDict):
    v: Literal[1]
    op: Literal["define"]
    definitions: list[LookupResponseDefineDefinitionsItem]

class SourceRecord(TypedDict):
    id: str
    name: str
    type: Optional[str]
    aliases: list[str]
    attributes: Attributes
    url: Optional[str]
    as_of: Optional[str]
    quote: Optional[str]

class LookupResponseDescribe(TypedDict):
    v: Literal[1]
    op: Literal["describe"]
    record: Optional[SourceRecord]

class LookupResponseV5Error(TypedDict):
    code: Literal["unsupported", "not_found", "rate_limited", "error"]
    message: str
    retry_after: Optional[float]

class LookupResponseV5(TypedDict):
    v: Literal[1]
    op: LookupOp
    error: LookupResponseV5Error

LookupResponse = Union[LookupResponseResolve, LookupResponseScope, LookupResponseDefine, LookupResponseDescribe, LookupResponseV5]

class SourcesLookupResultPrivacy(TypedDict):
    dropped: list[str]
    truncated: bool
    flag_blocked: bool

class SourcesLookupResult(TypedDict):
    request_id: LookupRequestId
    state: Literal["answered", "pending", "requeued", "new", "blocked"]
    response: Optional[LookupResponse]
    work_item_id: Optional[WorkItemId]
    privacy: SourcesLookupResultPrivacy
    receipt: Receipt

class SourcesScopeRequestScope(TypedDict):
    kind: ScopeKind
    anchor: str
    depth: NotRequired[int]
    name: NotRequired[str]

class SourcesScopeRequest(TypedDict):
    scope: SourcesScopeRequestScope
    source: NotRequired[Slug]
    allow_cached: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class SourcesScopeResultPrivacy(TypedDict):
    dropped: list[str]
    truncated: bool
    flag_blocked: bool

class SourcesScopeResult(TypedDict):
    request_id: LookupRequestId
    state: Literal["answered", "pending", "requeued", "new", "blocked"]
    response: Optional[LookupResponse]
    work_item_id: Optional[WorkItemId]
    privacy: SourcesScopeResultPrivacy
    receipt: Receipt

class SourcesAnswerRequest(TypedDict):
    request_id: LookupRequestId
    response: ModelAnswer
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class SourcesAnswerResult(TypedDict):
    request_id: LookupRequestId
    accepted: bool
    issues: list[ValidationIssue]
    work_item_id: Optional[WorkItemId]
    receipt: Receipt

class GoldFileFactsItem(TypedDict):
    doc_id: DocId
    subject: EntityId
    predicate: Predicate
    object: str
    assertion_mode: AssertionMode
    supersedes_slot: bool
    optional: bool

class GoldFileCommitmentsItem(TypedDict):
    doc_id: DocId
    kind: RecordKind
    text_contains: str
    owner: Optional[EntityId]
    optional: bool

class GoldFile(TypedDict):
    version: Literal[1]
    facts: list[GoldFileFactsItem]
    commitments: list[GoldFileCommitmentsItem]

class EvalScoreRequest(TypedDict):
    gold: GoldFile
    doc_ids: NotRequired[list[DocId]]

class EvalScoreResultFacts(TypedDict):
    extracted: Count
    matched: Count
    corrections: Count
    missed: Count
    recall: Optional[Confidence]
    corrections_per_100: Optional[float]
    extra_items: list[str]
    missed_items: list[str]

class EvalScoreResultCommitments(TypedDict):
    extracted: Count
    matched: Count
    corrections: Count
    missed: Count
    recall: Optional[Confidence]
    corrections_per_100: Optional[float]
    extra_items: list[str]
    missed_items: list[str]

class EvalScoreResult(TypedDict):
    facts: EvalScoreResultFacts
    commitments: EvalScoreResultCommitments
    verdict: Literal["go", "tune", "pivot", "no_data"]

class AuditTailRequest(TypedDict):
    since_seq: NotRequired[int]
    types: NotRequired[list[AuditType]]
    limit: NotRequired[int]

class AuditTailResult(TypedDict):
    events: list[AuditEvent]
    next_seq: Optional[int]

class GraphNeighbourhoodRequest(TypedDict):
    entity: str
    depth: NotRequired[int]
    kinds: NotRequired[list[str]]
    include_staged: NotRequired[bool]
    mentions: NotRequired[bool]
    as_of: NotRequired[IsoDate]
    max_nodes: NotRequired[int]

class GraphNeighbourhoodResultEntity(TypedDict):
    entity_id: str
    name: str
    type: Optional[EntityType]
    distance: NotRequired[int]

class GraphNeighbourhoodResultNodesItem(TypedDict):
    entity_id: str
    name: str
    type: Optional[EntityType]
    distance: NotRequired[int]

class GraphNeighbourhoodResultEdgesItemEvidenceItem(TypedDict):
    quote: Optional[Quote]
    doc_id: Optional[str]
    doc_date: Optional[IsoDate]
    doc_title: NotRequired[Optional[str]]
    fact_id: Optional[str]
    mode: Optional[AssertionMode]
    possible_hr: NotRequired[bool]
    quote_withheld: NotRequired[Literal["possible_hr"]]

class GraphNeighbourhoodResultEdgesItem(TypedDict):
    source: str
    target: str
    predicate: Literal["uses", "owns", "reports_to", "member_of", "replaces", "part_of", "depends_on", "related_to", "co_mention"]
    confirmed: bool
    status: Literal["confirmed", "contested", "staged", "co_mention"]
    layer: Literal["fact", "co_mention"]
    evidence: list[GraphNeighbourhoodResultEdgesItemEvidenceItem]
    evidence_count: NotRequired[Count]
    flags: NotRequired[list[str]]
    source_name: NotRequired[str]
    target_name: NotRequired[str]
    direction: NotRequired[Literal["forward", "inverse"]]
    relation: NotRequired[str]
    fact: NotRequired[Literal[false]]
    weight: NotRequired[float]
    score: NotRequired[float]
    docs: NotRequired[Count]
    doc_ids: NotRequired[list[str]]
    step_from: NotRequired[str]
    step_to: NotRequired[str]
    text: NotRequired[str]

class GraphNeighbourhoodResultCounts(TypedDict):
    nodes: Count
    edges: Count
    confirmed: Count
    staged: Count
    co_mentions: Count
    quotes_withheld: NotRequired[Count]

class GraphNeighbourhoodResultResolutionItem(TypedDict):
    surface: str
    entity_id: str
    name: Optional[str]
    how: Literal["likely_variant"]
    reasons: list[str]

class GraphNeighbourhoodResult(TypedDict):
    entity: GraphNeighbourhoodResultEntity
    depth: int
    nodes: list[GraphNeighbourhoodResultNodesItem]
    edges: list[GraphNeighbourhoodResultEdgesItem]
    counts: GraphNeighbourhoodResultCounts
    truncated: bool
    as_of: NotRequired[IsoDate]
    resolution: NotRequired[list[GraphNeighbourhoodResultResolutionItem]]

class GraphPathRequest(TypedDict):
    source: str
    target: str
    max_hops: NotRequired[int]
    include_staged: NotRequired[bool]
    mentions: NotRequired[bool]
    k: NotRequired[int]
    as_of: NotRequired[IsoDate]

class GraphPathResultSource(TypedDict):
    entity_id: str
    name: str
    type: Optional[EntityType]
    distance: NotRequired[int]

class GraphPathResultTarget(TypedDict):
    entity_id: str
    name: str
    type: Optional[EntityType]
    distance: NotRequired[int]

class GraphPathResultPathsItemHopsItemEvidenceItem(TypedDict):
    quote: Optional[Quote]
    doc_id: Optional[str]
    doc_date: Optional[IsoDate]
    doc_title: NotRequired[Optional[str]]
    fact_id: Optional[str]
    mode: Optional[AssertionMode]
    possible_hr: NotRequired[bool]
    quote_withheld: NotRequired[Literal["possible_hr"]]

class GraphPathResultPathsItemHopsItem(TypedDict):
    source: str
    target: str
    predicate: Literal["uses", "owns", "reports_to", "member_of", "replaces", "part_of", "depends_on", "related_to", "co_mention"]
    confirmed: bool
    status: Literal["confirmed", "contested", "staged", "co_mention"]
    layer: Literal["fact", "co_mention"]
    evidence: list[GraphPathResultPathsItemHopsItemEvidenceItem]
    evidence_count: NotRequired[Count]
    flags: NotRequired[list[str]]
    source_name: NotRequired[str]
    target_name: NotRequired[str]
    direction: NotRequired[Literal["forward", "inverse"]]
    relation: NotRequired[str]
    fact: NotRequired[Literal[false]]
    weight: NotRequired[float]
    score: NotRequired[float]
    docs: NotRequired[Count]
    doc_ids: NotRequired[list[str]]
    step_from: NotRequired[str]
    step_to: NotRequired[str]
    text: NotRequired[str]

class GraphPathResultPathsItem(TypedDict):
    hops: list[GraphPathResultPathsItemHopsItem]
    length: int
    confirmed: bool

class GraphPathResultResolutionItem(TypedDict):
    surface: str
    entity_id: str
    name: Optional[str]
    how: Literal["likely_variant"]
    reasons: list[str]

class GraphPathResult(TypedDict):
    source: GraphPathResultSource
    target: GraphPathResultTarget
    max_hops: int
    status: Literal["FOUND", "NO_PATH"]
    tier: Optional[Literal["confirmed", "staged", "co_mention"]]
    paths: list[GraphPathResultPathsItem]
    as_of: NotRequired[IsoDate]
    resolution: NotRequired[list[GraphPathResultResolutionItem]]

class GraphExportRequest(TypedDict):
    format: NotRequired[Literal["json", "graphml"]]
    include_staged: NotRequired[bool]
    mentions: NotRequired[bool]
    as_of: NotRequired[IsoDate]

class GraphExportResultNodesItem(TypedDict):
    entity_id: str
    name: str
    type: Optional[EntityType]
    distance: NotRequired[int]

class GraphExportResultEdgesItemEvidenceItem(TypedDict):
    quote: Optional[Quote]
    doc_id: Optional[str]
    doc_date: Optional[IsoDate]
    doc_title: NotRequired[Optional[str]]
    fact_id: Optional[str]
    mode: Optional[AssertionMode]
    possible_hr: NotRequired[bool]
    quote_withheld: NotRequired[Literal["possible_hr"]]

class GraphExportResultEdgesItem(TypedDict):
    source: str
    target: str
    predicate: Literal["uses", "owns", "reports_to", "member_of", "replaces", "part_of", "depends_on", "related_to", "co_mention"]
    confirmed: bool
    status: Literal["confirmed", "contested", "staged", "co_mention"]
    layer: Literal["fact", "co_mention"]
    evidence: list[GraphExportResultEdgesItemEvidenceItem]
    evidence_count: NotRequired[Count]
    flags: NotRequired[list[str]]
    source_name: NotRequired[str]
    target_name: NotRequired[str]
    direction: NotRequired[Literal["forward", "inverse"]]
    relation: NotRequired[str]
    fact: NotRequired[Literal[false]]
    weight: NotRequired[float]
    score: NotRequired[float]
    docs: NotRequired[Count]
    doc_ids: NotRequired[list[str]]
    step_from: NotRequired[str]
    step_to: NotRequired[str]
    text: NotRequired[str]

class GraphExportResultCounts(TypedDict):
    nodes: Count
    edges: Count
    confirmed: Count
    staged: Count
    co_mentions: Count
    quotes_withheld: NotRequired[Count]

class GraphExportResult(TypedDict):
    format: Literal["json", "graphml"]
    nodes: NotRequired[list[GraphExportResultNodesItem]]
    edges: NotRequired[list[GraphExportResultEdgesItem]]
    counts: NotRequired[GraphExportResultCounts]
    graphml: NotRequired[str]

class RegistryUndoRequest(TypedDict):
    event_id: RegistryEventId
    force: NotRequired[bool]
    idempotency_key: IdempotencyKey
    actor: NotRequired[ActorRef]

class RegistryUndoResult(TypedDict):
    undone: str
    event_id: RegistryEventId
    revert_id: NotRequired[Optional[RegistryEventId]]
    rebind_needed: NotRequired[bool]
    message: NotRequired[str]
    audit_id: NotRequired[str]
    receipt: Receipt

class RegistryEventsRequest(TypedDict):
    status: NotRequired[str]
    entity_id: NotRequired[EntityId]
    include_reverted: NotRequired[bool]
    limit: NotRequired[int]
    offset: NotRequired[int]

class RegistryEventsResultEventsItem(TypedDict):
    event_id: RegistryEventId
    line: int
    status: str
    entity_id: Optional[str]
    surface: Optional[str]
    actor: Optional[str]
    decided_at: Optional[str]
    reverted: bool
    event: dict[str, Any]

class RegistryEventsResult(TypedDict):
    events: list[RegistryEventsResultEventsItem]
    total: Count
    next_offset: Optional[int]

class WorkspaceApi(Protocol):
    def capabilities(self, req: WorkspaceCapabilitiesRequest) -> Capabilities:
        """Capability negotiation: spec/storage/ontology versions, operations, work-item kinds, limits. Call first. [read-only]"""
        ...
    def create(self, req: WorkspaceCreateRequest) -> WorkspaceCreateResult:
        """Create a new workspace (storage + policies). Fails if the location already holds one. [mutating]"""
        ...
    def open(self, req: WorkspaceOpenRequest) -> WorkspaceOpenResult:
        """Open an existing workspace and return its descriptor and capabilities. The only place configuration enters. [read-only]"""
        ...
    def migrate(self, req: WorkspaceMigrateRequest) -> WorkspaceMigrateResult:
        """Apply forward-only storage migrations (transactional; backup reference taken first). dry_run lists the steps. [mutating]"""
        ...
    def verify(self, req: WorkspaceVerifyRequest) -> WorkspaceVerifyResult:
        """Integrity checks: ids re-derive from content, registry events replay to the same state, no orphans, invariants hold. [read-only]"""
        ...
    def export(self, req: WorkspaceExportRequest) -> WorkspaceExportResult:
        """Page through an export (JSON Lines records in dependency order). Read-only; the file is the client's. [read-only]"""
        ...
    def import_(self, req: WorkspaceImportRequest) -> WorkspaceImportResult:
        """Replay export records into a workspace (merge, or replace an empty one). dry_run validates only. [mutating]"""
        ...
    def stats(self, req: WorkspaceStatsRequest) -> Stats:
        """Counts by object and state. [read-only]"""
        ...

class DocumentsApi(Protocol):
    def put(self, req: DocumentsPutRequest) -> DocumentsPutResult:
        """Add a document or a new revision of it (same external_key, changed text). Chunks it deterministically. [mutating]"""
        ...
    def get(self, req: DocumentsGetRequest) -> DocumentsGetResult:
        """One document; text and chunks only when requested. `revision` selects the text and chunks of an older revision (default: the current one); `document.revision` is always the current revision. [read-only]"""
        ...
    def revisions(self, req: DocumentsRevisionsRequest) -> DocumentsRevisionsResult:
        """Every revision of a document, oldest first: text and raw hashes, anchor date, ingest time (metadata), the revision it supersedes and, for a revision >= 2, how many chunks were new / changed / unchanged against its predecessor. A document with one revision lists one. [read-only]"""
        ...
    def diff(self, req: DocumentsDiffRequest) -> DocumentsDiffResult:
        """What changed between two revisions of a document: a section-aware text diff (sections paired by heading, lines diffed) and the facts and records the newer revision added, withdrew or changed (same slot / same record topic). Defaults: to_rev = the current revision, from_rev = to_rev - 1. [read-only]"""
        ...
    def list(self, req: DocumentsListRequest) -> DocumentsListResult:
        """Manifest listing with filters (state, fidelity, flags, age, dates). [read-only]"""
        ...
    def delete(self, req: DocumentsDeleteRequest) -> DocumentsDeleteResult:
        """Soft-delete: the document and its derived rows leave retrieval and the fold; history stays and it can be re-put. [mutating]"""
        ...
    def flag(self, req: DocumentsFlagRequest) -> DocumentsFlagResult:
        """Add or remove document flags (e.g. possible_hr blocks the document from every outside lookup). [mutating]"""
        ...

class TasksApi(Protocol):
    def plan(self, req: TasksPlanRequest) -> TasksPlanResult:
        """Create work items for documents from their state. Deterministic ids: replanning an unchanged document creates nothing. [mutating]"""
        ...
    def get(self, req: TasksGetRequest) -> TasksGetResult:
        """One work item, optionally with its rendered prompt. [read-only]"""
        ...
    def next(self, req: TasksNextRequest) -> TasksNextResult:
        """Lease the next available work item(s) for a worker (lapsed leases are settled first: attempts + 1). A worker holds at most 10 leases; lease_seconds is clamped to 30..3600. Idempotent per key: a replay returns the same leases. doc_ids: serve only these documents, in this order (not with doc_id); exclude_doc_ids: never these. With either, `waiting` names up to 50 documents skipped because their step is leased elsewhere or must be reviewed by another worker. reclaim_own: the live leases this worker id already holds (on the selected documents) are returned first, same lease id, fresh expiry: a worker restarted after a crash resumes its own items (only for a caller that knows no other process uses the id). [mutating]"""
        ...
    def heartbeat(self, req: TasksHeartbeatRequest) -> TasksHeartbeatResult:
        """Extend a lease (never shortens it). A lease that lapsed is gone: the item returned to the pool with attempts + 1 (or needs_attention at max_attempts). [mutating]"""
        ...
    def submit(self, req: TasksSubmitRequest) -> SubmitResult:
        """Submit the answer for a leased work item. Rejection returns issues with fix hints, counts as an attempt and keeps the lease; at max_attempts the item becomes needs_attention and the lease is released. [mutating]"""
        ...
    def release(self, req: TasksReleaseRequest) -> TasksReleaseResult:
        """Give a leased item back. error: back to pending, attempts + 1 (needs_attention at the cap); cannot_do / too_large / privacy_block: needs_attention, attempts unchanged; cancelled_by_user: cancelled. [mutating]"""
        ...
    def redo(self, req: TasksRedoRequest) -> TasksRedoResult:
        """Reopen exactly ONE accepted step: its answer moves to history, every other answer stays, the document's reconcile output is marked stale. The item returns to pending (attempts reset) and gets a new step_token. [mutating]"""
        ...
    def stale_guide(self, req: TasksStaleGuideRequest) -> TasksStaleGuideResult:
        """Documents with steps answered under a guide older than min_version (default: the current guide) or under an unrecorded one. [read-only]"""
        ...
    def requeue(self, req: TasksRequeueRequest) -> TasksRequeueResult:
        """A person returns a needs_attention (dead) or cancelled item to the pool with attempts reset to 0. [mutating]"""
        ...
    def status(self, req: TasksStatusRequest) -> TasksStatusResult:
        """Progress per document and the items that need a person. relations_total / relations_done count the relations steps (kind extract_relations) of a document that has them (0 / absent otherwise); stage is `reviewed` only when every step of the document is answered, relations steps included. [read-only]"""
        ...
    def reconcile(self, req: TasksReconcileRequest) -> TasksReconcileResult:
        """Deterministic pass 4: merge duplicates, ingest facts/records, stage open-world items, open clarifications, derive, auto-promote. [mutating]"""
        ...

class FactsApi(Protocol):
    def query(self, req: QueryRequest) -> QueryResult:
        """Everything known about an entity, surface or text: confirmed and (by default) unconfirmed facts and commitments. [read-only]"""
        ...
    def ask(self, req: AskRequest) -> AskResult:
        """Fold one slot over confirmed facts as of a date. via_object answers 'who owns X'; a set predicate (member_of, uses, owns) answers a SET of objects, or with via_object of subjects. Unconfirmed rows ride alongside. [read-only]"""
        ...
    def search(self, req: FactsSearchRequest) -> FactsSearchResult:
        """Ranked token search over facts, staged facts, commitments and document titles (BM25 with a sqrt idf, stemming, phrases, exclusions, registry aliases, filters). Deterministic: same database, same bytes. [read-only]"""
        ...
    def describe(self, req: FactsDescribeRequest) -> FactsDescribeResult:
        """One claim in full: the fact or staged fact, dismissals, corroboration, links and the decisions that touched it. [read-only]"""
        ...
    def dismiss(self, req: FactsDismissRequest) -> FactsDismissResult:
        """Mark a claim wrong (claim-keyed: re-extractions of the same claim inherit the dismissal). History is kept. [mutating]"""
        ...
    def restore(self, req: FactsRestoreRequest) -> FactsRestoreResult:
        """Undo a dismissal. [mutating]"""
        ...
    def history(self, req: FactsHistoryRequest) -> FactsHistoryResult:
        """Change over time. view slot: every value of one slot (target_date, status, owner, any predicate) in order, where and when stated, what superseded it, restatements (stale ones are no change), contested values. slips / owners: every target-date / owner change in a window with old, new, delta in days and source. decisions: records with supersession links. as_of: only what was known then; doc + revision: what that revision stated. [read-only]"""
        ...
    def timeline(self, req: FactsTimelineRequest) -> FactsTimelineResult:
        """How a thing changed: every status / target_date value of a surface or entity (with its fold role) and the records that mention it, grouped by document in date order; a record whose due date a later document restates is marked superseded. [read-only]"""
        ...

class CommitmentsApi(Protocol):
    def query(self, req: CommitmentsQueryRequest) -> CommitmentsQueryResult:
        """Commitment records with server-side filters: text, kind, status (one or a list), owner (id, alias, surface or first name), due window, overdue as of a date, document (id or title words), unresolved owner, stated_by (who WROTE the sentence: the author of its correspondence block, matched like owner and separate from it); group_by doc, owner or entity. [read-only]"""
        ...
    def asks(self, req: CommitmentsAsksRequest) -> CommitmentsAsksResult:
        """My open asks (AS-6): the actions a person owns or was asked to do as the workspace's reader (owner OR addressee), with status, due date, source and who asked, by urgency: overdue (up to 14 days late), due within 7 days, upcoming, undated, then stale (older overdue), then done (with include_done). Copies of one ask across thread copies collapse into one row. person defaults to the workspace owner; as_of to the workspace clock. [read-only]"""
        ...
    def report(self, req: CommitmentsReportRequest) -> CommitmentsReportResult:
        """Prepared views: open actions, by owner, overdue, promotion candidates (unresolved owners). [read-only]"""
        ...

class EntitiesApi(Protocol):
    def get(self, req: EntitiesGetRequest) -> EntitiesGetResult:
        """One entity with aliases, external refs and the decisions that shaped it; with the page: relations, open actions owed, decisions, risks / blockers, the status / target_date timeline, the documents that link it and the entities named with it (related: co-mentions, never facts), bounded, each row with its quote. [read-only]"""
        ...
    def search(self, req: EntitiesSearchRequest) -> EntitiesSearchResult:
        """Find entities by text (id, name, alias, first name, matcher variants). [read-only]"""
        ...
    def create(self, req: EntitiesCreateRequest) -> EntitiesCreateResult:
        """Create an entity (a Decision of action new_entity). The slug becomes ent_<slug>; omitted slug is derived from the name. [mutating]"""
        ...
    def alias(self, req: EntitiesAliasRequest) -> EntitiesAliasResult:
        """Add a surface form to an entity (Decision alias). Staged facts that now resolve are promoted by the core. [mutating]"""
        ...
    def retype(self, req: EntitiesRetypeRequest) -> EntitiesRetypeResult:
        """Change an entity's type (Decision retype); staged type-conflict facts that now validate are promoted. [mutating]"""
        ...
    def merge_suggest(self, req: EntitiesMergeSuggestRequest) -> EntitiesMergeSuggestResult:
        """Pairs of entities that may be the same thing. Suggestions only; merging is a clarification decision. [read-only]"""
        ...
    def split(self, req: EntitiesSplitRequest) -> EntitiesSplitResult:
        """Split a conflated entity in two: create new_entity_id and move the named aliases to it (flagged, reversible: registry.undo). Commitment and staged rows whose written surface is a moved alias are rebound at once; confirmed facts follow on the next replay of the stored answers. [mutating]"""
        ...
    def alias_remove(self, req: EntitiesAliasRemoveRequest) -> EntitiesAliasRemoveResult:
        """Take aliases off an entity (registry event alias_remove; flagged, reversible: registry.undo). Commitment and staged rows bound only through one of them are unbound. [mutating]"""
        ...

class ClarificationsApi(Protocol):
    def queue(self, req: ClarificationsQueueRequest) -> ClarificationsQueueResult:
        """The single inbox: clarification groups, contested slots, type conflicts, auto decisions to review, stale decisions. [read-only]"""
        ...
    def answer(self, req: ClarificationsAnswerRequest) -> ClarificationsAnswerResult:
        """Apply one answer to a whole group. basis says who stands behind it; policy agent_answers decides what an agent_suggestion does (queue, apply, or reject). [mutating]"""
        ...
    def undo(self, req: ClarificationsUndoRequest) -> ClarificationsUndoResult:
        """Revert decisions (aliases, created entities, promotions, bound owners). Refuses when later work depends on one. [mutating]"""
        ...
    def stats(self, req: ClarificationsStatsRequest) -> ClarificationsStatsResult:
        """What answering the first 20/50/100 groups (or all groups of a kind) unblocks. [read-only]"""
        ...
    def enrich(self, req: ClarificationsEnrichRequest) -> ClarificationsEnrichResult:
        """Ask the configured sources about groups: queues lookup work items (or serves cached answers). No I/O here. [mutating]"""
        ...
    def stale(self, req: ClarificationsStaleRequest) -> ClarificationsStaleResult:
        """Decisions and pre-filled suggestions that later evidence or registry changes made out of date. [read-only]"""
        ...
    def pack(self, req: ClarificationsPackRequest) -> ClarificationsPackResult:
        """The top groups as plain questions with a closed list of answers, plus the index that maps the answers back (the `clarify pack` loop: any person or agent can answer without knowing the registry). [read-only]"""
        ...
    def apply_pack(self, req: ClarificationsApplyPackRequest) -> ClarificationsApplyPackResult:
        """Apply the answers of a question pack: one decision per answered group; unanswered and skipped groups are untouched. dry_run changes nothing. [mutating]"""
        ...

class AutoApi(Protocol):
    def run(self, req: AutoRunRequest) -> AutoRunResult:
        """Evaluate definitions and promote what clears the policy thresholds. Flagged, reversible, replayable. dry_run changes nothing. [mutating]"""
        ...
    def log(self, req: AutoLogRequest) -> AutoLogResult:
        """Automatic decisions, newest first, with confidence, rule and evidence. [read-only]"""
        ...
    def review(self, req: AutoReviewRequest) -> AutoReviewResult:
        """Review one automatic decision: confirm (becomes a human decision) or leave (seen, unchanged). [mutating]"""
        ...
    def revert(self, req: AutoRevertRequest) -> AutoRevertResult:
        """Revert an automatic decision; its effects (alias, entity, promotions) are undone exactly. [mutating]"""
        ...

class SourcesApi(Protocol):
    def list(self, req: SourcesListRequest) -> SourcesListResult:
        """Configured sources with state and queue depth. No credentials. [read-only]"""
        ...
    def check(self, req: SourcesCheckRequest) -> SourcesLedgerSync:
        """Validate source configuration and show exactly what a sample request would send after the privacy policy. [read-only]"""
        ...
    def lookup(self, req: SourcesLookupRequest) -> SourcesLookupResult:
        """Ask a source (resolve, define, describe). Cached answer, or a queued lookup work item for a wrapper to perform. [mutating]"""
        ...
    def scope(self, req: SourcesScopeRequest) -> SourcesScopeResult:
        """Enumerate a named set (team_of, org_of, group, project, custom) through a source; same queue semantics as lookup. [mutating]"""
        ...
    def answer(self, req: SourcesAnswerRequest) -> SourcesAnswerResult:
        """Supply the answer to a queued lookup out of band (a person or a tool-using agent). Validated like a submission. [mutating]"""
        ...

class EvalApi(Protocol):
    def score(self, req: EvalScoreRequest) -> EvalScoreResult:
        """Score the workspace's facts and commitments against a gold file: corrections per 100 extracted facts and the verdict. [read-only]"""
        ...

class AuditApi(Protocol):
    def tail(self, req: AuditTailRequest) -> AuditTailResult:
        """Newest audit events after a sequence number; the log is append-only and never holds document text. [read-only]"""
        ...

class GraphApi(Protocol):
    def neighbourhood(self, req: GraphNeighbourhoodRequest) -> GraphNeighbourhoodResult:
        """The entities within `depth` hops of an entity and the edges that reach them, computed from the folds (live set members, slot winners), staged edges with both ends resolved (include_staged) and, from the entity itself, co-mentions (mentions: never facts). `kinds` filters by predicate, inverse name (used_by, replaced_by, ...) or co_mention. [read-only]"""
        ...
    def path(self, req: GraphPathRequest) -> GraphPathResult:
        """How two entities are related: up to k shortest paths of at most max_hops, over confirmed edges first, then staged ones, then (mentions) co-mentions; `tier` names the edges that found it. NO_PATH is a status, not an error. [read-only]"""
        ...
    def export(self, req: GraphExportRequest) -> GraphExportResult:
        """The whole graph for a viewer: JSON nodes and edges (format json) or a GraphML document (format graphml). The quotes of possible_hr documents are left out (quote null, quote_withheld). [read-only]"""
        ...

class RegistryApi(Protocol):
    def undo(self, req: RegistryUndoRequest) -> RegistryUndoResult:
        """Undo one registry event by its id. The log is append-only: a revert event is appended and the replay skips the event. Refused (UNDO_BLOCKED) while a later live event depends on it (undo that one first). [mutating]"""
        ...
    def events(self, req: RegistryEventsRequest) -> RegistryEventsResult:
        """The registry-log events, newest first, with the ids registry.undo takes. [read-only]"""
        ...

class TksError(Exception):
    error: Error

class Workspace:
    """One client per workspace. Transport (in-process, HTTP, MCP) is an implementation detail."""
    workspace: WorkspaceApi
    documents: DocumentsApi
    tasks: TasksApi
    facts: FactsApi
    commitments: CommitmentsApi
    entities: EntitiesApi
    clarifications: ClarificationsApi
    auto: AutoApi
    sources: SourcesApi
    eval: EvalApi
    audit: AuditApi
    graph: GraphApi
    registry: RegistryApi
    @staticmethod
    def open(location: WorkspaceLocation, read_only: bool = False) -> Workspace: ...
    def close(self) -> None: ...
