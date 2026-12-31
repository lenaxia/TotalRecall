#!/usr/bin/env python3
"""Deterministic synthetic corpus generator: the Lanterns corpus of the kill test (a fictional manager, Dana Okafor, and the team Lanterns).

    python3 conformance/tools/corpusgen/lanterns.py --out DIR [--seed 20261212]

Writes DIR/docs/<id>.md, manifest.json, ground_truth.json and questions.json. Python 3 standard library only; every random
choice comes from random.Random(seed), so a seed names the corpus byte for byte (the conformance area `scale` references it by
seed and by the sha256 of its slice, and builds it in the runner instead of committing it). Vendored unchanged from the kill
test's generator (2026-12-12) except for the --out / --seed arguments; every name, project and system in it is invented.
"""
import calendar
import json
import os
import re
import uuid
from datetime import date, timedelta
import random

import sys
# DI-2 (debuginfo, 2026-12-30): --out is required and --help prints the usage. The default used to be conformance/tools/scale/corpus
# inside the checkout, so a bare run (or `--help`, which was ignored) wrote 450 untracked files into the repository; conformance-rs
# always passes --out under its own scratch root ($TMPDIR/tks-conf-run-*), removed when it exits.
if '--out' not in sys.argv[1:-1] or '-h' in sys.argv or '--help' in sys.argv:
    sys.stderr.write('usage: lanterns.py --out DIR [--seed N]   (writes DIR/docs/*.md, manifest.json, ground_truth.json, questions.json)\n')
    sys.exit(0 if ('-h' in sys.argv or '--help' in sys.argv) else 2)
_SEED = int(sys.argv[sys.argv.index('--seed') + 1]) if '--seed' in sys.argv else 20261212
R = random.Random(_SEED)
OUT = sys.argv[sys.argv.index('--out') + 1]
DOCS_DIR = os.path.join(OUT, 'docs')
START, END, TODAY = date(2026, 6, 1), date(2026, 12, 11), date(2026, 12, 12)
MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August',
          'September', 'October', 'November', 'December']
WDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
TEAM = 'Lanterns'


# ---------------------------------------------------------------- date helpers
def ds(d):
    return d.isoformat() if d else None


def md(d):
    return f"{d.month}/{d.day}"


def lng(d):
    return f"{MONTHS[d.month - 1]} {d.day}"


def dd(n):
    return timedelta(days=n)


def wdate(d):
    while d.weekday() >= 5:
        d += dd(1)
    return d


def friday_of(d):
    return d + dd(4 - d.weekday()) if d.weekday() <= 4 else d + dd(11 - d.weekday())


def next_weekday(d, wd):
    n = (wd - d.weekday()) % 7 or 7
    return d + dd(n)


def eom(d):
    return date(d.year, d.month, calendar.monthrange(d.year, d.month)[1])


def cap(s):
    return s[0].upper() + s[1:]


def pick(seq):
    return R.choice(seq)


def rid(n=12, alpha='abcdefghijklmnopqrstuvwxyz0123456789'):
    return ''.join(R.choice(alpha) for _ in range(n))


def ruuid():
    return str(uuid.UUID(int=R.getrandbits(128), version=4))


def due_phrase(m, quirk=False):
    """Return (due_date or None, phrase as written) relative to meeting date m."""
    k = R.choices(['fri', 'nexttue', 'eow', 'eom', 'nextweek', 'md', 'none'],
                  [18, 10, 12, 8, 10, 22, 20])[0]
    if k == 'fri':
        d = next_weekday(m, 4) if m.weekday() >= 4 else friday_of(m)
        if quirk:
            return d, 'Friday'
        return d, pick([f"by Friday ({md(d)})", "by Friday"])
    if k == 'nexttue':
        d = m + dd(7 - m.weekday() + 1)
        return d, 'Next Tuesday' if quirk else 'by next Tuesday'
    if k == 'eow':
        d = friday_of(m) if m.weekday() < 4 else next_weekday(m, 4)
        return d, 'EOW' if quirk else 'by EOW'
    if k == 'eom':
        d = eom(m)
        if (d - m).days < 4:
            d = eom(d + dd(1))
            return d, 'End of next month' if quirk else 'by the end of next month'
        return d, 'End of month' if quirk else 'by end of month'
    if k == 'nextweek':
        d = friday_of(m) + dd(7) if m.weekday() <= 4 else next_weekday(m, 4) + dd(7)
        return d, 'Next week' if quirk else 'by next week'
    if k == 'md':
        d = m + dd(R.randint(5, 25))
        return d, md(d) if quirk else f"by {md(d)}"
    return None, None


# ---------------------------------------------------------------- people
PEOPLE = {}
GIVEN = {}


def person(given, sur, role, team, **kw):
    login = (given[0] + re.sub('[^a-z]', '', sur.lower()))[:8].lower()
    base, i = login, 2
    while login in PEOPLE:
        login = base[:7] + str(i)
        i += 1
    assert given not in GIVEN, given
    PEOPLE[login] = dict(login=login, given=given, surname=sur, name=f"{given} {sur}",
                         role=role, team=team, **kw)
    GIVEN[given] = login
    return login


ME = person('Dana', 'Okafor', 'Software Development Manager', TEAM)
REPORTS = [person(g, s, r, TEAM, manager=ME) for g, s, r in [
    ('Ilsa', 'Brandvold', 'Senior Software Engineer'), ('Tomasz', 'Quillan', 'Software Engineer II'),
    ('Priyanka', 'Desrosiers', 'Software Engineer II'), ('Oren', 'Valcourt', 'Senior Software Engineer'),
    ('Mirela', 'Haszard', 'Software Engineer I'), ('Kwabena', 'Ostrowe', 'Software Engineer II'),
    ('Signe', 'Takahara', 'Systems Engineer'), ('Lucan', 'Ferriday', 'Software Engineer II'),
    ('Ines', 'Marchbank', 'Software Engineer I')]]
# two reports leave mid-period: one moves to a partner team, one leaves the company
DEPARTURES = {REPORTS[1]: (date(2026, 8, 21), 'move', 'Kestrel'),
              REPORTS[5]: (date(2026, 10, 16), 'leave', None)}
PARTNER_TEAMS = {
    'Saltmarsh': ('storage platform', [('Hollis', 'Varga'), ('Annika', 'Strand'), ('Desmond', 'Okwelu'), ('Fenna', 'Rautio')]),
    'Kestrel': ('region infrastructure', [('Rasmus', 'Odegaard'), ('Yetunde', 'Calloway'), ('Piers', 'Montclair'), ('Soraya', 'Lindqvist')]),
    'Ironfern': ('security engineering', [('Matthias', 'Pell'), ('Chiara', 'Wexley'), ('Dmitri', 'Saroyan'), ('Noor', 'Haddington')]),
    'Brightwater': ('build and deployment tooling', [('Emeric', 'Tolland'), ('Gwendolyn', 'Abara'), ('Viktor', 'Esselmont'), ('Haruka', 'Penhallow')]),
    'Quarry': ('ML platform', [('Callum', 'Ferrante'), ('Adaeze', 'Morrow'), ('Joaquin', 'Talbridge'), ('Elske', 'Vanterpool')]),
}
PARTNERS = {}
for _t, (_desc, _names) in PARTNER_TEAMS.items():
    PARTNERS[_t] = []
    for _i, (_g, _s) in enumerate(_names):
        PARTNERS[_t].append(person(_g, _s, 'Software Development Manager' if _i == 0 else 'Software Engineer', _t))
ALL_PARTNERS = [p for t in PARTNERS.values() for p in t]
LEADERS = [person('Marisol', 'Etxebarria', 'Senior Manager, Lumen Services', 'Lumen leadership'),
           person('Gideon', 'Achterberg', 'Director, Lumen', 'Lumen leadership'),
           person('Renata', 'Solvik', 'VP, Lumen and Storage', 'Lumen leadership'),
           person('Augustin', 'Blackwood', 'Director, Engineering Operations', 'Lumen leadership')]
PMS = [person('Yusra', 'Thorne', 'Technical Program Manager', 'Lumen programs'),
       person('Benedikt', 'Aalto', 'Technical Program Manager', 'Lumen programs'),
       person('Linnea', 'Castellano', 'Program Manager', 'Lumen programs')]
PEOPLE[ME]['manager'] = LEADERS[0]
OTHER_SDMS = ['Okonkwo, Tamsin', 'Vasquez-Rhee, Arlo', 'Lindgren, Pasha', 'Mbeki-Strand, Ola',
              'Corrigan, Wes', 'Halloran, Juno', 'Sato-Brennan, Rhys']


def G(login):
    return PEOPLE[login]['given'] if login in PEOPLE else login


def FULL(login):
    return PEOPLE[login]['name'] if login in PEOPLE else login


def hdr_name(login):
    p = PEOPLE[login]
    return f"{p['surname']}, {p['given']}"


def is_team(login):
    return login == ME or login in REPORTS or login == TEAM


def available(d, exclude=()):
    out = []
    for r in REPORTS:
        if r in DEPARTURES and (d >= DEPARTURES[r][0] - dd(7) or DEP_ANNOUNCED.get(r)):
            continue
        if r not in exclude:
            out.append(r)
    return out


DEP_ANNOUNCED = {}

# ---------------------------------------------------------------- projects
PROJECT_DEFS = [
    ('Kiln', 'storage migration', 'Migrate Lumen object metadata from the legacy vaultline store to beaconstore.',
     ['beaconstore', 'vaultline', 'kiln-backfill', 'lumen-index'], 'standard', 'Saltmarsh'),
    ('Farfield', 'region build', 'Stand up the full Lumen service stack in the new Halden region.',
     ['region-bootstrap', 'lumen-api', 'glowcache', 'beaconstore'], 'standard', 'Kestrel'),
    ('Sunset Gate', 'API deprecation', 'Retire the Lumen v1 API and move every caller to the v2 API.',
     ['lumen-api', 'lumen-gateway', 'lumen-client-sdk'], 'dialup', 'Brightwater'),
    ('Clearwater', 'pipeline health', 'Bring every Lanterns pipeline to green with automated rollback and full canary coverage.',
     ['lumen-pipeline', 'canary-runner', 'build-fleet'], 'standard', 'Brightwater'),
    ('Ironclad', 'security remediation', 'Close the open findings from the spring security review across Lanterns services.',
     ['wickbroker', 'keyward', 'lumen-api'], 'standard', 'Ironfern'),
    ('Lightbox', 'feature launch', 'Launch shared collections for Lumen customers.',
     ['collections-svc', 'lumen-api', 'glowcache'], 'dialup', 'Saltmarsh'),
    ('Augur', 'ML-assisted feature', 'Suggest likely owners for incoming Lumen tickets with a ranking model.',
     ['augur-ranker', 'tallow-features', 'lumen-api'], 'dialup', 'Quarry'),
    ('Thrift', 'cost reduction', 'Cut Lumen fleet cost by right-sizing hosts and trimming cache tiers.',
     ['fleet-scaler', 'glowcache', 'beaconstore'], 'standard', 'Saltmarsh'),
    ('Lethe', 'data retention and deletion', 'Build the retention and deletion service that enforces customer data lifetimes.',
     ['lethe-sweeper', 'beaconstore', 'audit-ledger'], 'standard', 'Ironfern'),
    ('Nightjar', 'on-call tooling', 'Give the on-call engineer a chat assistant that routes alarms and drafts tickets.',
     ['nightjar-bot', 'alarm-router', 'wickbroker'], 'standard', 'Brightwater'),
    ('Bridgewell', 'partner integration', 'Integrate Lumen collections with the Harborline partner portal.',
     ['bridgewell-adapter', 'webhook-relay', 'lumen-gateway'], 'cancel', 'Kestrel'),
    ('Crucible', 'load test and game day', 'Run a recurring load-test and game-day program for Lumen.',
     ['crucible-driver', 'lumen-api', 'glowcache'], 'standard', 'Quarry'),
]
ALL_SVCS = sorted({s for p in PROJECT_DEFS for s in p[3]})
PROJ = {}
SLIP_REASONS = [
    'the replication soak found checksum mismatches in {svc}',
    'the {pt} team moved their {svc} capacity delivery',
    'the security review asked for an extra penetration test on {svc}',
    'load tests showed {svc} could not hold peak traffic yet',
    'two engineers were pulled into incident follow-ups for {svc}',
    'the caller tracker still showed dozens of clients on the old {svc} path',
    'the quota increase for {svc} in the new account is still pending',
    'the {svc} schema change needed a second design review',
    'the holiday change freeze removed two deployment weeks',
    'the {pt} team found a data-consistency bug in {svc}',
]
CANCEL_REASON = 'Harborline paused its portal program, so the integration has no consumer this year'


# ---------------------------------------------------------------- filler vocabulary
CONCEPTS = ['retry budgets', 'backpressure', 'shard rebalancing', 'cold-start latency', 'cache eviction',
            'schema evolution', 'idempotency tokens', 'connection pooling', 'request hedging', 'partition skew',
            'lease renewal', 'checksum validation', 'token refresh', 'write amplification', 'tail latency',
            'queue depth', 'fan-out reads', 'throttling headroom', 'config drift', 'dependency pinning',
            'canary analysis', 'log sampling', 'heap pressure', 'DNS caching', 'TLS handshakes', 'bulk deletes',
            'tombstone compaction', 'replication lag', 'quota accounting', 'alarm fatigue', 'feature flag sprawl',
            'batch sizing', 'circuit breakers', 'warm pools', 'index rebuilds', 'clock skew', 'payload compression',
            'hot keys', 'pagination cursors', 'deployment bake time']
SITUATIONS = ['the last regional failover drill', 'peak traffic on weekday mornings', 'the most recent deployment wave',
              'a partial outage in a dependency', 'the overnight backfill runs', 'a noisy-neighbor episode on shared hosts',
              'the holiday traffic forecast', 'a recent customer escalation', 'the quarterly game day',
              'synthetic load from the canaries', 'the migration dry runs', 'a burst of malformed requests',
              'the certificate rotation window', 'a slow rollout through the pipeline', 'the month-end billing spike',
              'a host-replacement wave in the fleet']
METRICS = ['p99 latency', 'error rate', 'throttle count', 'cache hit ratio', 'CPU utilization', 'replication lag',
           'queue age', 'deployment success rate', 'alarm volume', 'cost per million requests', 'page count',
           'build duration', 'storage footprint', 'connection churn']
TRENDS = ['creeping up', 'flat', 'noisy', 'improving slowly', 'spiky', 'trending down', 'above the old baseline',
          'back to normal', 'oddly bimodal']
PERIODS = ['the last two weeks', 'the past month', 'the last few deployments', 'recent weeks', 'the past several days',
           'this sprint', 'the previous quarter', 'the last handful of on-call shifts']
FILLER_T = [
    "{p} walked the group through how {svc} handles {c} during {sit}.",
    "The {met} for {svc} has been {tr} over {per}, and most of the discussion centered on whether {c} explains it.",
    "{p} noted that {c} in {svc} was originally tuned for a much smaller fleet, which is part of why the behavior during {sit} looked unusual.",
    "There was a long back-and-forth about {c} versus {c2}; {p} argued the first matters more for {proj}, while {p2} thought the second dominates in practice.",
    "For context, {svc} sits in front of {svc2}, so any change in {c} shows up there first.",
    "{p2} shared a graph of {met} from {sit}, and the shape of the curve matched what the {pt} team described earlier.",
    "Several people were surprised that {svc} still relies on {c}, since the original notes for {proj} described a different approach.",
    "The conversation drifted into the history of {svc}: it started as a side project, grew quickly, and picked up {c} along the way.",
    "{p} explained the difference between how {svc} and {svc2} treat {c}, which cleared up some confusion from earlier.",
    "Nobody had a firm explanation for the {met} pattern, though {c} and {c2} were both mentioned as plausible contributors.",
    "The {pt} team's view, as relayed by {p}, is that {c} is mostly a symptom rather than a cause.",
    "Looking at {per}, the {met} numbers for {proj} are {tr}, which is roughly in line with expectations given {sit}.",
    "{p2} described an experiment from {per} in which {c} was varied on a single host, and the results were inconclusive.",
    "Part of the difficulty is that {svc} emits very little telemetry about {c}, so most of what the group knows comes from indirect signals.",
    "{p} reminded everyone that {proj} touches {svc}, {svc2} and a handful of internal tools, so the blast radius of changes there is wide.",
    "The group compared notes on {sit} and found that the {met} spike lined up with a change in {c}.",
    "{p2} mentioned that the {pt} team went through a similar exercise with their own stack and ended up simplifying {c}.",
    "There is general agreement that {c} is the least understood part of {svc}, even among people who have worked on it for years.",
    "Some of the confusion came from terminology: {p} uses the phrase {c} to mean something slightly different from what the runbooks describe.",
    "The discussion touched on how {proj} interacts with {c}, mostly as background for people who joined the effort recently.",
    "{p} pulled up the dashboards, and the {met} for {svc} looked {tr} across {per}.",
    "It was pointed out that {svc2} has its own notion of {c}, and the two do not always agree.",
    "{p2} asked how {c} behaves under {sit}, and {p} answered with an example from an earlier incident review.",
    "The current behavior of {svc} is a reasonable compromise between {c} and {c2}, at least according to {p}.",
    "Most of the time on this topic went to clarifying what the {met} numbers mean rather than to any new direction.",
    "{p} gave a short summary of the {pt} team's architecture, focusing on where {c} enters the picture.",
    "As background, {proj} was scoped around {svc}, but in practice much of the effort has landed on {svc2}.",
    "{p2} observed that {c} problems tend to cluster around {sit}, which matches anecdotal reports from on-call.",
    "The group looked at a sample of request traces from {svc}, and the slow ones all showed heavy {c}.",
    "{p} described how the on-call rotation experiences {c}: mostly as noise in the alarms rather than as customer impact.",
    "The relationship between {met} and {c} is not linear, according to {p2}, and simple extrapolation tends to mislead.",
    "{p} talked about lessons from {sit}, especially around {c} and how quickly it changed the picture.",
    "A few people shared their mental model of {svc}, and the models differed mainly in how they account for {c}.",
    "The {met} chart for {svc2} came up as well, though it is noisier and harder to read than the one for {svc}.",
    "{p2} noted that documentation for {c} in {svc} is scattered across several wiki pages and old design notes.",
    "There was some appreciation for how stable {svc} has been over {per}, despite all the attention paid to {c}.",
    "{p} compared the situation to an earlier period on {svc2}, when {c} was the main topic for weeks.",
    "The conversation clarified that {proj} does not change {c} directly; it changes the traffic mix that {c} reacts to.",
    "{p2} said the {pt} team mostly sees {svc} through its {met}, which makes {c} effects look larger than they are.",
    "Nobody disputed the overall picture, but the details of {c} in {svc} remain fuzzy for most of the group.",
    "{p} explained that {sit} is a useful stress case because it exercises {c} and {c2} at the same time.",
    "Questions from the newer engineers were mostly about {c}, which suggests the onboarding notes cover the rest well.",
    "The {met} numbers quoted in the previous review were computed slightly differently, which accounts for some of the apparent change.",
    "{p2} sketched the request path from {svc} to {svc2} on the shared screen and marked where {c} is applied.",
    "The data from {per} suggests that {c} is a smaller factor for {proj} than the earlier estimates implied.",
    "{p} recalled that the first version of {svc} had no {c} at all, and the current design grew out of {sit}.",
    "A side discussion covered how other teams in the org approach {c}, with {p2} summarizing what the {pt} team does.",
    "The {met} for {proj} traffic is hard to isolate because {svc} serves several other workloads on the same hosts.",
    "{p2} pointed at a dip in {met} during {sit} and connected it to {c2} rather than to {c}.",
    "In the end the group was comfortable with its understanding of {c}, even if the {met} graph still has some unexplained bumps.",
]
SECTION_TOPICS = ['retry behavior', 'capacity picture', 'alarm hygiene', 'rollout status', 'deployment safety',
                  'latency investigation', 'dependency review', 'migration progress', 'operational load', 'cost trends',
                  'test coverage', 'design questions', 'customer feedback', 'observability gaps', 'traffic patterns',
                  'storage growth', 'release readiness', 'incident follow-ups', 'partner coordination', 'runbook quality']


class Ctx:
    def __init__(self, people, projs):
        self.people = [p for p in people if p in PEOPLE] or list(REPORTS)
        self.projs = projs or [p[0] for p in PROJECT_DEFS]

    def svcs(self):
        out = []
        for p in self.projs:
            out += PROJ[p]['services'] if p in PROJ else []
        return out or ALL_SVCS


def sent(ctx, tpl=None):
    t = pick(tpl or FILLER_T)
    ppl = ctx.people
    p = G(pick(ppl))
    others = [G(x) for x in ppl if G(x) != p] or [G(pick(REPORTS))]
    proj = pick(ctx.projs)
    svc = pick(PROJ[proj]['services']) if proj in PROJ else pick(ALL_SVCS)
    svc2 = pick([s for s in ALL_SVCS if s != svc])
    c = pick(CONCEPTS)
    c2 = pick([x for x in CONCEPTS if x != c])
    return t.format(p=p, p2=pick(others), proj=proj, svc=svc, svc2=svc2, c=c, c2=c2, sit=pick(SITUATIONS),
                    met=pick(METRICS), tr=pick(TRENDS), per=pick(PERIODS),
                    pt=PROJ[proj]['partner'] if proj in PROJ else pick(list(PARTNER_TEAMS)))


WL_T = [
    "Looked at the {met} graphs for {svc} across {per}; the pattern is {tr} and lines up with {sit}.",
    "Checked the host-level logs on a sample of {svc} hosts and found heavy {c} on the slow requests.",
    "The {svc} dashboards show {met} {tr} since the last deployment, so {c} is the main suspect.",
    "Compared the affected {svc} hosts with healthy ones; the only visible difference is in {c}.",
    "Pinged the {pt} team about {svc2}; they see nothing unusual on their side.",
    "Pulled a set of request traces from {svc}; about a third of them spend most of their time in {c}.",
    "This looks similar to what happened during {sit}, when {c2} was involved.",
    "No customer-visible errors in the last hour, but {met} is still {tr}.",
    "Confirmed that {svc2} is healthy, which narrows this down to {svc} itself.",
    "The alarm cleared on its own, then fired again on two hosts; {c} on those hosts looks off.",
    "Rolled through the recent change log for {svc}; the only related change touched {c}.",
    "Metrics for {svc} in the other stages look normal, so this is limited to production.",
    "Attaching the {met} graph for {per} for reference.",
    "Talked to {p2} about it; the history of {c} in {svc} explains some of what we see.",
    "Error logs mention {c} timeouts, mostly on requests that fan out to {svc2}.",
    "Mitigation so far: drained the two worst hosts; {met} improved but did not fully recover.",
    "Impact is limited to a small share of requests during {sit}.",
    "Updated the ticket with the current {met} numbers; still {tr}.",
]


def para(ctx, n=None, inserts=(), tpl=None):
    if tpl is not None:
        ss = [sent(ctx, tpl) for _ in range(n or R.randint(5, 10))]
    else:
        ss = [sent(ctx) for _ in range(n or R.randint(5, 10))]
    for ins in inserts:
        ss.insert(R.randint(0, len(ss)), ins)
    return ' '.join(ss)


def heading(ctx):
    proj = pick(ctx.projs)
    base = pick(PROJ[proj]['services'] + [proj]) if proj in PROJ else pick(ALL_SVCS)
    return cap(f"{base} {pick(SECTION_TOPICS)}")


def sections(ctx, n, inserts, pmin=2, pmax=5):
    """n discussion sections (heading + paragraphs); inserts are spread over them."""
    secs = [[heading(ctx), [[] for _ in range(R.randint(pmin, pmax))]] for _ in range(n)]
    for ins in inserts:
        s = pick(secs)
        pick(s[1]).append(ins)
    out = []
    for h, paras in secs:
        out.append(h)
        for ins in paras:
            out.append(para(ctx, inserts=ins))
            out.append('')
    return out


# ---------------------------------------------------------------- item templates
ACTION_T = [
    ('finish the soak test for {svc}', '{svc} soak test'),
    ('submit the CR fixing retries in {svc}', 'retry fix CR for {svc}'),
    ('write the rollback runbook for {svc}', '{svc} rollback runbook'),
    ('update the {svc} latency dashboard with the new p99 widgets', '{svc} latency dashboard update'),
    ('file the quota increase request for {svc} in the new account', '{svc} quota increase request'),
    ('add alarms on {svc} queue age', '{svc} queue-age alarms'),
    ('draft the {proj} launch checklist', '{proj} launch checklist'),
    ('run the load test against {svc} at two times peak', '{svc} 2x peak load test'),
    ('clean up the stale feature flags in {svc}', '{svc} feature flag cleanup'),
    ('write the post-incident summary for the {svc} throttling event', '{svc} throttling post-incident summary'),
    ('benchmark the {svc} batch API with the new payload sizes', '{svc} batch API benchmark'),
    ('migrate the {svc} canaries to the new canary-runner fleet', '{svc} canary migration'),
    ('review the {svc} IAM policies for unused permissions', '{svc} IAM policy review'),
    ('rotate the {svc} service credentials in keyward', '{svc} credential rotation'),
    ('patch the {svc} hosts to the current OS baseline', '{svc} OS baseline patching'),
    ('document the {svc} on-call playbook for {proj}', '{svc} on-call playbook'),
    ('set up the {proj} dashboard for the weekly review', '{proj} weekly-review dashboard'),
    ('prototype the {svc} to {svc2} streaming path', '{svc}-to-{svc2} streaming prototype'),
    ('estimate the cost delta of moving {svc} to the smaller host type', '{svc} host-type cost estimate'),
    ('enable automated rollback on the {svc} pipeline', '{svc} automated rollback'),
    ('add integration tests for the {svc} error paths', '{svc} error-path integration tests'),
    ('reproduce the {svc} timeout seen during the game day', '{svc} game-day timeout repro'),
    ('write the threat model for {svc}', '{svc} threat model'),
    ('backfill the missing {svc} metrics for the cost report', '{svc} metrics backfill'),
    ('schedule the {proj} design review with the {pt} team', '{proj} design review scheduling'),
    ('profile the {svc} heap usage under the new traffic mix', '{svc} heap profiling'),
    ('trim the {svc} log retention to the new policy', '{svc} log retention change'),
    ('wire {svc} into the alarm-router escalation rules', '{svc} alarm-router wiring'),
    ('validate the {svc} deletion path against the retention spec', '{svc} deletion-path validation'),
    ('collect the list of clients still calling {svc} v1 endpoints', '{svc} v1 caller list'),
    ('tune the {svc} cache TTLs for the collections workload', '{svc} cache TTL tuning'),
    ('add a dry-run mode to {svc}', '{svc} dry-run mode'),
    ('verify the {svc} DNS failover in the Halden region', '{svc} DNS failover check'),
    ('fix the flaky {svc} unit tests in the pipeline', '{svc} flaky test fix'),
    ('remove the deprecated {svc} config keys', '{svc} config key cleanup'),
    ('measure the {svc} cold-start time after the dependency upgrade', '{svc} cold-start measurement'),
    ('set the {svc} throttling limits for the partner traffic', '{svc} partner throttling limits'),
    ('upgrade the {svc} client library to the current major version', '{svc} client library upgrade'),
    ('export the {svc} audit events to audit-ledger', '{svc} audit export'),
    ('add a capacity alarm for {svc} disk usage', '{svc} disk capacity alarm'),
    ('write the {proj} game-day scenario for {svc}', '{proj} game-day scenario for {svc}'),
    ('compare the {svc} error budget against the {proj} launch bar', '{svc} error budget check'),
]
DANA_ADDR_T = [
    ('send Dana the {svc} soak results', '{svc} soak results for Dana'),
    ('share the {proj} staffing estimate with Dana', '{proj} staffing estimate'),
    ('give Dana a written summary of the {svc} capacity gap', '{svc} capacity gap summary'),
    ('send Dana the draft {proj} design doc for review', '{proj} design doc draft'),
    ('send Dana the {svc} error-budget numbers for the ops review', '{svc} error-budget numbers'),
    ('walk Dana through the {svc} rollback plan', '{svc} rollback plan walkthrough'),
    ('send Dana the list of open {svc} findings', '{svc} open findings list'),
    ('write Dana a one-pager on the {proj} dependencies', '{proj} dependency one-pager'),
    ('send Dana the {svc} cost breakdown by account', '{svc} cost breakdown by account'),
    ('share the {proj} test plan with Dana', '{proj} test plan'),
    ('send Dana a written update on the {svc} migration blockers', '{svc} migration blocker update'),
    ('send Dana the {proj} milestone dates for the planning doc', '{proj} milestone dates for planning'),
    ('send Dana the {svc} on-call load numbers', '{svc} on-call load numbers'),
    ('give Dana the {proj} demo before the director review', '{proj} demo for Dana'),
]
DANA_OWN_T = [
    ('get {p} access to the {svc} production accounts', '{svc} production access for {p}'),
    ('raise the {proj} headcount question with Marisol', '{proj} headcount question'),
    ('ask the {pt} team about the {svc} capacity timeline', '{svc} capacity timeline question'),
    ("review {p}'s {svc} design notes", "{p}'s {svc} design notes review"),
    ('add {proj} to the next ops review agenda', '{proj} ops review agenda slot'),
    ('sponsor the {svc} production access exception for {p}', '{svc} access exception for {p}'),
    ('confirm the {proj} priorities with Gideon', '{proj} priority confirmation'),
    ('find a second reviewer for the {svc} changes', '{svc} second reviewer'),
]
ASK_T = [
    ('review the {proj} capacity plan', '{proj} capacity plan review'),
    ('approve the exception request for {svc}', '{svc} exception approval'),
    ('nominate an engineer for the {proj} game day', '{proj} game-day nominee'),
    ('send the Lanterns headcount forecast for {proj}', '{proj} headcount forecast'),
    ('sign off on the {svc} launch checklist', '{svc} launch checklist sign-off'),
    ('confirm the {proj} on-call coverage over the holidays', '{proj} holiday on-call coverage'),
    ('share the {svc} cost breakdown for the finance review', '{svc} cost breakdown for finance'),
    ('add a {proj} section to the monthly business review', '{proj} MBR section'),
    ('review the {svc} threat model before the security sync', '{svc} threat model review'),
    ('approve the production access request for the {proj} contractors', '{proj} contractor access approval'),
    ('pick a date for the {proj} go/no-go call', '{proj} go/no-go date'),
    ('send the list of Lanterns services that still call {svc} v1', '{svc} v1 usage list'),
    ('confirm Lanterns can take the {svc} pager rotation from the {pt} team', '{svc} pager handoff'),
    ('review the draft {proj} customer announcement', '{proj} customer announcement review'),
    ('sign the {svc} data-handling attestation', '{svc} data-handling attestation'),
    ('provide the {proj} risk summary for the director review', '{proj} risk summary'),
    ('approve the {svc} budget request', '{svc} budget approval'),
    ('review the {proj} postmortem draft', '{proj} postmortem review'),
    ('confirm the owner for the {svc} certificate renewals', '{svc} certificate owner'),
    ('send feedback on the {proj} operating plan narrative', '{proj} operating plan feedback'),
    ('approve the {svc} change freeze exception', '{svc} freeze exception'),
    ('share the {proj} hiring needs for the planning cycle', '{proj} hiring needs'),
]
RISK_T = [
    ('the {svc} backfill could saturate {svc2} write capacity during peak hours', '{svc} backfill saturating {svc2}', 'the backfill now runs behind a rate limiter'),
    ('{svc} has no tested rollback path for the schema change', '{svc} schema rollback gap', 'the rollback was rehearsed in the gamma stage'),
    ('the {pt} team may not deliver the {svc} capacity in time', '{svc} capacity delivery', 'the capacity landed early'),
    ('a single engineer holds most of the {svc} operational knowledge', '{svc} knowledge concentration', 'two more engineers shadowed the {svc} on-call'),
    ('clients pinned to old {svc} SDK versions could break at cutover', 'old {svc} SDK clients', 'the remaining clients upgraded'),
    ('the {svc} certificate chain expires before the migration finishes', '{svc} certificate expiry', 'the certificates were renewed'),
    ('{svc} cost could exceed the budget at full dial-up', '{svc} cost overrun', 'the cache tier was right-sized'),
    ('the {svc} deletion job could remove records still under legal hold', '{svc} legal-hold deletion', 'the job now checks the hold list first'),
    ('alarm noise from {svc} could hide a real outage during the launch', '{svc} alarm noise', 'the noisy alarms were tuned'),
    ('model drift in {svc} could degrade suggestions after launch', '{svc} model drift', 'a weekly drift report is in place'),
    ('{svc} depends on a {svc2} API that is itself being deprecated', '{svc} dependency on the old {svc2} API', '{svc} moved to the replacement API'),
    ('the {svc} load test environment does not match production sizing', '{svc} load test sizing', 'the test fleet was resized'),
    ('{svc} has no alarm on silent data loss during the cutover', '{svc} silent data loss', 'a reconciliation alarm was added'),
]
BLOCKER_T = [
    ('a quota increase from the {pt} team', 'the {pt} team granted the quota increase'),
    ('security review sign-off for {svc}', 'the security review signed off'),
    ('the {svc2} API change', 'the {svc2} change deployed'),
    ('access to the Halden test accounts', 'the access request was approved'),
    ('a fix in the shared build tooling', 'the {pt} team shipped the tooling fix'),
    ("the {svc2} team's schema review", 'the schema review finished'),
    ('hardware for the {svc} load-test fleet', 'the hosts arrived'),
]
BLOCK_WORK = ['rollout', 'backfill', 'cutover', 'load test', 'canary migration', 'integration', 'capacity test', 'gamma deployment']
DEC_T = [
    ('Use the {svc} batch API for the {proj} backfill', 'it halves the request count against {svc2}', 'how the {proj} backfill calls {svc}'),
    ('Keep the {svc} retry budget at three attempts', 'raising it doubled tail latency in the soak test', 'the {svc} retry budget'),
    ('Dial up {proj} by region rather than by customer cohort', 'regional rollback is simpler to execute', 'how {proj} is dialed up'),
    ('Store {proj} audit events in audit-ledger instead of a new table', 'audit-ledger already meets the retention requirements', 'where {proj} audit events live'),
    ('Run the {proj} game day on a Tuesday', 'Tuesday has the most on-call coverage', 'the {proj} game-day schedule'),
    ('Drop the custom {svc} cache layer', 'glowcache covers the same access pattern', 'the custom {svc} cache layer'),
    ('Gate the {svc} launch on two clean weeks of canaries', 'the last launch regressed within a week', 'the {svc} launch gate'),
    ('Move {svc} alarms to alarm-router before the holiday freeze', 'paging rules are easier to audit there', 'the {svc} alarms'),
    ('Ship {proj} behind a per-account feature flag', 'it lets support enable it for escalations', 'how {proj} is gated for customers'),
    ('Retire the {svc} v1 endpoints in two waves', 'the second wave covers the slow-moving internal callers', 'retiring the {svc} v1 endpoints'),
    ('Use the smaller host type for the {svc} fleet', 'the soak test showed CPU headroom above forty percent', 'the {svc} host type'),
    ('Keep {proj} out of the December change freeze scope', 'the remaining work is configuration only', '{proj} and the December freeze'),
    ('Train the {svc} model weekly instead of daily', 'daily retraining showed no measurable gain', 'the {svc} training cadence'),
    ('Have {svc} write through {svc2} rather than directly to storage', 'it keeps a single write path for auditing', 'the {svc} write path'),
    ('Track {proj} dependencies in the shared tracker owned by the TPM', 'status had drifted across three documents', 'tracking {proj} dependencies'),
    ('Pin the {svc} client library until the {proj} cutover is done', 'the new major version changes the timeout defaults', 'the {svc} client library version'),
]
MILESTONE_NAMES = ['Design approved', 'Prototype complete', 'Beta in gamma stage', 'Backfill complete',
                   'Client migration complete', 'Region ready for traffic', 'Security review passed',
                   'Runbooks published', 'Load test passed', 'Partner sandbox live', 'Model offline evaluation passed']
CAMPAIGNS = [
    ('access review', 'complete the access review for every service your team owns'),
    ('OS baseline patching', 'patch all hosts to the current OS baseline'),
    ('certificate rotation', 'rotate every certificate that expires before year end'),
    ('client library version parity', 'move every service to the supported client library major version'),
    ('operational readiness review', 'submit an operational readiness review for each tier-1 service'),
    ('holiday readiness', 'file the holiday readiness checklist for each customer-facing service'),
    ('cost tagging', 'tag every account with a cost center and an owner'),
    ('dependency inventory', 'register all third-party dependencies in the inventory'),
    ('runbook audit', 'confirm every alarm links to a current runbook'),
    ('data classification', 'classify every datastore your team owns'),
    ('on-call health survey', 'have every on-call engineer fill out the on-call health survey'),
    ('region evacuation drill', 'run a region-evacuation drill for each tier-1 service'),
    ('logging hygiene', 'remove customer identifiers from service logs'),
    ('deprecated runtime removal', 'move every service off the deprecated runtime'),
]
TICKET_CAMPAIGNS = [
    ('Security patching', 'patch the {svc} hosts to the current kernel baseline', 'roll the kernel patch to the {svc} canary hosts',
     'All {svc} hosts report the current kernel baseline in the fleet inventory.'),
    ('Version parity', 'move {svc} to the supported runtime minor version', 'deploy the {svc} runtime bump to the gamma stage',
     'The {svc} deployment manifest pins the supported runtime version in every stage.'),
    ('Certificate rotation', 'rotate the {svc} TLS certificates before expiry', 'rotate the {svc} certificates in the beta stage',
     'No {svc} certificate in the inventory expires within the next 60 days.'),
    ('Access review', 'complete the access review for the {svc} production accounts', 'remove the stale principals from the {svc} accounts',
     'Every principal with access to the {svc} production accounts has an owner and a recorded justification.'),
]
OPS_ISSUES = ['{svc} p99 latency alarm in the prod stage', 'Customer reports intermittent 503s from {svc}',
              '{svc} queue age above threshold', 'Elevated throttles on {svc} after deployment',
              '{svc} disk usage at 85 percent on several hosts', 'Duplicate deliveries reported from {svc}',
              '{svc} canary failing in the gamma stage', 'Memory growth on {svc} hosts after the last release',
              'Partner reports stale reads from {svc}', '{svc} error rate spike during the nightly batch']
TICKET_ACTION_T = [
    ('add a dashboard for {svc} queue age per partition', '{svc} per-partition queue dashboard'),
    ('push the {svc} config fix to all stages', '{svc} config fix rollout'),
    ('write the root-cause summary for this {svc} event', '{svc} root-cause summary'),
    ('add a regression test for the {svc} failure mode', '{svc} regression test'),
    ('raise the {svc} alarm threshold review with the on-call', '{svc} alarm threshold review'),
    ('replace the unhealthy {svc} hosts', '{svc} host replacement'),
    ('roll back the {svc} release in the remaining regions', '{svc} release rollback'),
    ('contact the affected customers about the {svc} errors', '{svc} customer follow-up'),
    ('tune the {svc} connection pool size', '{svc} connection pool tuning'),
    ('add request-level logging to {svc} for the failing path', '{svc} request logging'),
]


# ---------------------------------------------------------------- ground-truth model
ITEMS = {}
USED_TOPICS = set()
QUEUE = []
OPEN = {'open', 'reassigned', 'blocked'}
RKIND = {'action': 'action', 'ask': 'action', 'decision': 'decision', 'risk': 'risk', 'blocker': 'blocker',
         'milestone': 'milestone', 'deadline': 'milestone'}
INIT_STATUS = {'action': 'open', 'ask': 'open', 'decision': 'done', 'risk': 'open', 'blocker': 'blocked',
               'milestone': 'open', 'deadline': 'open'}
REC_STATUS = {'action': 'open', 'ask': 'open', 'decision': 'done', 'risk': 'open', 'blocker': 'blocked',
              'milestone': 'planned', 'deadline': 'planned'}


class Doc:
    def __init__(self, typ, sub, d, **kw):
        self.typ, self.sub, self.date = typ, sub, d
        self.id = None
        self.records, self.facts, self.flags = [], [], []
        self.text = ''
        self.projs = []
        self.__dict__.update(kw)


def check_quote(q):
    assert 20 <= len(q) <= 300, (len(q), q)
    assert '\n' not in q, q


def rec(doc, kind, text, owner, due, due_raw, status, subject, quote, iid):
    check_quote(quote)
    doc.records.append(dict(doc=doc.id, kind=kind, text=text, owner=owner, due=ds(due) if isinstance(due, date) else due,
                            due_raw=due_raw, status=status, subject=subject, quote=quote, iid=iid))


def fact(doc, subject, predicate, obj, valid_from, quote):
    check_quote(quote)
    doc.facts.append(dict(doc=doc.id, subject=subject, predicate=predicate, object=obj,
                          valid_from=ds(valid_from), quote=quote))


def topic_ok(t):
    if t in USED_TOPICS:
        return False
    USED_TOPICS.add(t)
    return True


def fill(tpl, proj, svc=None, p=None):
    P = PROJ[proj]
    svc = svc or pick(P['services'])
    svc2 = pick([s for s in ALL_SVCS if s != svc])
    return tpl.format(svc=svc, svc2=svc2, proj=proj, pt=P['partner'], p=G(p) if p else 'the new engineer'), svc


def choose(templates, projs, p=None, tries=80, ti=1):
    """Pick a template instance with an unused topic. Returns [proj, svc, *filled parts]."""
    for i in range(tries):
        proj = pick(projs if i < tries // 2 else list(PROJ))
        tpl = pick(templates)
        svc = pick(PROJ[proj]['services'])
        svc2 = pick([s for s in ALL_SVCS if s != svc])
        P = PROJ[proj]
        parts = [x.format(svc=svc, svc2=svc2, proj=proj, pt=P['partner'], p=G(p) if p else 'the new engineer')
                 for x in tpl]
        if topic_ok(parts[ti]):
            return [proj, svc] + parts
    raise RuntimeError('topic space exhausted')


def new_item(kind, proj, text, owner, doc, quote, due=None, due_raw=None, addressee=None, asked=False,
             d=None, topic=None, **meta):
    check_quote(quote)
    iid = f"I{len(ITEMS) + 1:04d}"
    d = d or doc.date
    it = dict(iid=iid, kind=kind, project=proj, text=text, owner=owner, created_owner=owner, addressee=addressee, asked_of_me=asked,
              due=ds(due), due_raw=due_raw, created_doc=doc.id, created_date=ds(d), status_now=INIT_STATUS[kind],
              history=[dict(doc=doc.id, date=ds(d), event='created', detail=text, quote=quote)],
              topic=topic, **meta)
    ITEMS[iid] = it
    rec(doc, RKIND[kind], text, owner, due, due_raw, REC_STATUS[kind], proj, quote, iid)
    return it


def hist(it, doc, event, detail, quote, d=None, rstatus=None, **upd):
    check_quote(quote)
    it['history'].append(dict(doc=doc.id, date=ds(d or doc.date), event=event, detail=detail, quote=quote))
    it.update(upd)
    rec(doc, RKIND[it['kind']], it['text'], it['owner'], it['due'], it['due_raw'] if event == 'created' else None,
        rstatus or ('done' if it['status_now'] == 'done' else REC_STATUS[it['kind']]), it['project'], quote, it['iid'])


def due_of(it):
    return date.fromisoformat(it['due']) if it['due'] else None


def q(d, ev, iid=None, proj=None, window=21, **data):
    QUEUE.append(dict(date=d, ev=ev, iid=iid, proj=proj, data=data, expire=d + dd(window)))


def ev_valid(e, d):
    if e['expire'] < d:
        return False
    if e['iid']:
        it = ITEMS[e['iid']]
        if it['status_now'] not in OPEN:
            return False
        o = it['owner']
        if e['ev'] != 'reassign' and o in DEPARTURES and d >= DEPARTURES[o][0] - dd(7):
            return False
    if e['proj'] and PROJ[e['proj']]['status'] in ('cancelled', 'done') and e['ev'] != 'p_status':
        return False
    return True


def ev_owner(e):
    return ITEMS[e['iid']]['owner'] if e['iid'] else None


def ev_proj(e):
    return ITEMS[e['iid']]['project'] if e['iid'] else e['proj']


def claim(doc, pred, limit):
    global QUEUE
    QUEUE = [e for e in QUEUE if ev_valid(e, doc.date) or e['date'] > doc.date]
    out = []
    for e in sorted(QUEUE, key=lambda e: e['date']):
        if len(out) >= limit:
            break
        if e['date'] <= doc.date and pred(e):
            out.append(e)
    for e in out:
        QUEUE.remove(e)
    return out


def team_pred(e):
    o = ev_owner(e)
    return e['ev'] in ('depart', 'campaign_done') or (o is not None and is_team(o))


def plan_followups(it, d):
    """Schedule what happens to an item later (placed only if a suitable later document exists)."""
    kind = it['kind']
    late = d >= date(2026, 11, 10)
    iid = it['iid']
    if kind in ('action', 'ask'):
        due = due_of(it) or d + dd(R.randint(7, 25))
        p_done = (0.30 if late else 0.62) if kind == 'action' else (0.2 if late else 0.42)
        r = R.random()
        if it['due'] and R.random() < 0.2:
            new = due + dd(R.randint(3, 14))
            q(max(d + dd(1), due - dd(R.randint(0, 3))), 'due_moved', iid, new=new)
            due = new
        if r < p_done:
            q(max(d + dd(1), due + dd(R.randint(-5, 3))), 'done', iid, window=18)
        elif r < p_done + 0.07 and kind == 'action':
            q(d + dd(R.randint(5, 20)), 'reassign', iid)
    elif kind == 'blocker':
        if R.random() < 0.6:
            q(d + dd(R.randint(3, 20)), 'unblock', iid)
    elif kind == 'risk':
        if R.random() < 0.45:
            q(d + dd(R.randint(10, 45)), 'mitigate', iid, window=30)
    elif kind == 'milestone' and not it.get('final'):
        due = due_of(it)
        if R.random() < 0.25:
            new = due + dd(R.randint(7, 21))
            q(max(d + dd(1), due - dd(R.randint(2, 6))), 'due_moved', iid, new=new)
            due = new
        if R.random() < 0.75:
            q(max(d + dd(1), due + dd(R.randint(-3, 4))), 'done', iid)
    elif kind == 'deadline' and it.get('campaign'):
        due = due_of(it)
        if R.random() < 0.7:
            q(due - dd(R.randint(-3, 10)), 'campaign_done', iid, window=25)


# ---------------------------------------------------------------- project plan
def plan_projects():
    offsets = [0, 7, 14, 0, 35, 21, 42, 63, 28, 77, 49, 98]
    owners0 = [REPORTS[0], PARTNERS['Kestrel'][1], REPORTS[3], REPORTS[1], PARTNERS['Ironfern'][1], REPORTS[2],
               REPORTS[5], REPORTS[6], REPORTS[7], REPORTS[5], PARTNERS['Kestrel'][2], REPORTS[8]]
    slipping = set(R.sample(range(12), 8))
    changing = set(R.sample([i for i in range(12) if i != 10], 6))
    for i, (code, kindtxt, desc, svcs, arc, partner) in enumerate(PROJECT_DEFS):
        start = wdate(START + dd(offsets[i] + R.randint(0, 3)))
        P = dict(code=code, kind=kindtxt, description=desc, services=svcs, arc=arc, partner=partner, start=start,
                 owner=owners0[i], status='planning', target=None, owners=[], targets=[], design_doc=None,
                 final_iid=None)
        PROJ[code] = P
        T0 = wdate(start + dd(R.randint(80, 125)))
        if arc == 'cancel':
            P['cancel_date'] = wdate(date(2026, 10, 12) + dd(R.randint(0, 6)))
        T, plan = T0, []
        if i in slipping:
            for _ in range(R.randint(1, 3)):
                said = wdate(T - dd(R.randint(5, 20)))
                if said <= start + dd(25) or said >= END - dd(3) or said >= P.get('cancel_date', END):
                    break
                T2 = wdate(T + dd(R.randint(14, 42)))
                plan.append((said, T2))
                T = T2
        P['T0'], P['final'], P['slip_plan'] = T0, T, plan
        last_said = plan[-1][0] if plan else start
        q(wdate(start + dd(R.randint(14, 35))), 'p_status', proj=code, window=400, status='in progress')
        for said, T2 in plan:
            q(said, 'p_slip', proj=code, window=400, new=T2, reason=fill(pick(SLIP_REASONS), code)[0])
        if arc == 'cancel':
            q(P['cancel_date'], 'p_status', proj=code, window=400, status='cancelled')
        elif arc == 'dialup':
            s0 = max(T - dd(28), last_said + dd(5))
            span = (T - s0).days
            P['dial_dates'] = []
            for k, pct in enumerate([10, 25, 50, 100]):
                dday = wdate(s0 + dd(span * k // 3))
                P['dial_dates'].append((dday, pct))
                q(dday, 'p_status', proj=code, window=400, status=f"dial-up {pct}%", pct=pct)
            q(wdate(T + dd(7)), 'p_status', proj=code, window=400, status='done')
        else:
            q(T, 'p_status', proj=code, window=400, status='done')
        if i in changing:
            n = R.randint(1, 3)
            hi = (min(T, END, P.get('cancel_date', END)) - start).days - 5
            days = sorted(R.sample(range(30, max(34, hi)), n))
            for k in days:
                q(wdate(start + dd(k)), 'p_owner', proj=code, window=400)
    for r, (dday, how, team) in DEPARTURES.items():
        q(dday - dd(R.randint(4, 6)), 'depart', None, window=30, person=r)


# ---------------------------------------------------------------- document schedule
def build_schedule():
    docs = []
    d = START
    week = 0
    while d <= END:
        wd = d.weekday()
        if wd == 0 and d > START:
            week += 1
        if wd in (0, 2, 3):
            docs.append(Doc('STT_SUMMARY', 'standup', d))
        if wd == 1 and week % 2 == 0:
            docs.append(Doc('STT_SUMMARY', 'sprint', d))
        if wd == 2:
            docs.append(Doc('STT_SUMMARY', 'ops', d))
        if wd == 4:
            docs.append(Doc('EMAIL', 'status', d, group=0))
            docs.append(Doc('EMAIL', 'status', d, group=1))
        d += dd(1)
    wdays = [START + dd(i) for i in range((END - START).days + 1) if (START + dd(i)).weekday() < 5]
    for i in range(30):
        docs.append(Doc('STT_SUMMARY', 'oneonone', wdays[i * len(wdays) // 30 + R.randint(0, 3)]))
    for code, P in PROJ.items():
        docs.append(Doc('DESIGN_DOC', 'projdoc', P['start'], projs=[code]))
        for dday, pct in P.get('dial_dates', []):
            if dday <= END:
                docs.append(Doc('STT_SUMMARY', 'gonogo', dday, projs=[code], pct=pct))
    for e in QUEUE:
        if e['ev'] == 'p_owner' and e['date'] <= END:
            docs.append(Doc('STT_SUMMARY', 'sync', e['date'], projs=[e['proj']], handover=True))

    def active(d):
        return [c for c, P in PROJ.items() if P['start'] + dd(5) <= d <= min(P['final'] + dd(10), P.get('cancel_date', END))]
    n_sync = 20 - sum(1 for x in docs if x.sub == 'sync')
    n_gonogo = sum(1 for x in docs if x.sub == 'gonogo')
    for sub, n in [('design_review', 200 - 84 - 14 - 28 - 30 - n_gonogo - 20), ('sync', n_sync)]:
        for _ in range(n):
            dday = pick(wdays[10:])
            act = active(dday)
            docs.append(Doc('STT_SUMMARY', sub, dday, projs=[pick(act)]))
    for sub, n in [('ask', 30), ('campaign', 14), ('thread', 16), ('fyi', 14)]:
        for k in range(n):
            if sub == 'campaign':
                dday = wdays[k * (len(wdays) - 25) // n + R.randint(0, 4)]
            else:
                dday = pick(wdays[3:])
            docs.append(Doc('EMAIL', sub, dday, campaign=k if sub == 'campaign' else None))
    for sub, n in [('tk_campaign', 35), ('tk_ops', 55)]:
        for _ in range(n):
            dday = pick(wdays[2:-3])
            docs.append(Doc('TICKET', sub, dday))
    for _ in range(18):
        dday = pick(wdays[15:-5])
        docs.append(Doc('DESIGN_DOC', 'compdoc', dday, projs=[pick(active(dday))]))
    order = {'DESIGN_DOC': 0, 'TICKET': 1, 'STT_SUMMARY': 2, 'EMAIL': 3}
    docs.sort(key=lambda x: (x.date, order[x.typ], x.sub))
    seq = {}
    for x in docs:
        if x.typ in ('STT_SUMMARY', 'EMAIL'):
            pre = 'ms' if x.typ == 'STT_SUMMARY' else 'em'
            key = (pre, x.date)
            seq[key] = seq.get(key, 0) + 1
            x.id = f"{pre}-{x.date.strftime('%Y%m%d')}-{seq[key]:02d}"
        elif x.typ == 'TICKET':
            x.id = 'tk-' + ruuid()
        else:
            x.id = 'bu-' + rid(12)
    return docs


# ---------------------------------------------------------------- event rendering
DUE_REASONS = ['the test fleet was unavailable for two days', 'review feedback needed another revision',
               'an on-call week got in the way', 'a dependency slipped', 'the scope grew after the design review',
               'the gamma stage was frozen for a deployment hold', 'the first attempt surfaced a bug']


def nm(login):
    return G(login) if login in PEOPLE else login


def render_event(doc, e, style='prose'):
    """Apply a queued event to the ground truth and return the sentence (or bullet text) to place in doc."""
    ev, d = e['ev'], doc.date
    if e['iid']:
        it = ITEMS[e['iid']]
        t, o = it['topic'], it['owner']
    if ev == 'done':
        if it['kind'] == 'ask' and it['asked_of_me']:
            rq = G(it['requester'])
            s = pick([f"Dana said the {t} for {rq} is done.", f"Dana closed out {rq}'s request: the {t} is done."])
            if style == 'status':
                s = f"Done: {t} (Dana, for {rq})"
            elif style == 'reply':
                s = f"Closing the loop on your request: the {t} is done."
            elif style == 'worklog':
                s = f"Done: the {t} is taken care of."
        elif it['kind'] == 'milestone':
            s = f"The {it['project']} milestone \"{it['mname']}\" was reached on {lng(d)}."
            if style == 'status':
                s = f"Milestone reached: {it['mname']} ({it['project']})"
        else:
            s = pick([f"{nm(o)} confirmed the {t} is done.", f"{nm(o)} finished the {t}.",
                      f"The {t} is complete, according to {nm(o)}."])
            if style == 'status':
                s = f"Done: {t} ({nm(o)})"
        hist(it, doc, 'done', 'completed', s, status_now='done')
    elif ev == 'campaign_done':
        due = due_of(it)
        s = f"Lanterns finished the {it['campaign']} {'ahead of' if d <= due else 'after'} the {md(due)} deadline."
        hist(it, doc, 'done', 'completed', s, status_now='done')
    elif ev == 'due_moved':
        old, new = due_of(it), e['data']['new']
        if new <= d:
            new = d + dd(R.randint(5, 10))
        if style == 'status':
            s = f"{cap(t)} ({nm(o)}): moved from {md(old)} to {md(new)}"
        else:
            s = f"{nm(o)} said the {t} moves from {md(old)} to {md(new)} because {pick(DUE_REASONS)}."
        hist(it, doc, 'due_moved', f"{ds(old)} -> {ds(new)}", s, due=ds(new))
    elif ev == 'reassign':
        new = pick(available(d, exclude=[o]))
        if style == 'status':
            s = f"{cap(t)}: reassigned from {nm(o)} to {nm(new)}"
        else:
            s = pick([f"{nm(new)} picks up the {t} from {nm(o)}.", f"The {t} moves from {nm(o)} to {nm(new)}."])
        hist(it, doc, 'reassigned', f"{o} -> {new}", s, owner=new, rstatus='open',
             status_now='reassigned' if it['kind'] in ('action', 'ask') else it['status_now'])
    elif ev == 'unblock':
        s = f"{nm(o)} is no longer blocked on the {t}: {it['resolution']}."
        if style == 'status':
            s = f"Unblocked: {t} ({nm(o)})"
        hist(it, doc, 'done', 'unblocked', s, status_now='done')
    elif ev == 'mitigate':
        s = f"The risk on {t} is mitigated now that {it['mitigation']}."
        if style == 'status':
            s = f"Mitigated: {t}"
        hist(it, doc, 'status', 'mitigated', s, status_now='mitigated', rstatus='done')
    elif ev == 'p_owner':
        return project_owner_change(doc, e['proj'])
    elif ev == 'p_slip':
        P = PROJ[e['proj']]
        old, new = P['target'], e['data']['new']
        if new <= old:
            new = wdate(old + dd(21))
        s = f"The {P['code']} target date moves from {lng(old)} to {lng(new)} because {e['data']['reason']}."
        P['target'] = new
        P['targets'].append(dict(id=f"TD-{P['code'].replace(' ', '')}-{len(P['targets']) + 1}", date=ds(new),
                                 said_on=ds(d), doc=doc.id, reason=e['data']['reason'], quote=s))
        fact(doc, P['code'], 'target_date', ds(new), d, s)
        rec(doc, 'event', f"{P['code']} target date moved from {ds(old)} to {ds(new)}", P['owner'], new, None,
            'done', P['code'], s, P['final_iid'])
        it = ITEMS[P['final_iid']]
        if it['status_now'] in OPEN:
            hist(it, doc, 'due_moved', f"{ds(old)} -> {ds(new)}", s, due=ds(new))
    elif ev == 'p_status':
        return project_status(doc, e['proj'], e['data'])
    elif ev == 'depart':
        r = e['data']['person']
        dday, how, team = DEPARTURES[r]
        if how == 'move':
            s = f"{FULL(r)} is moving to the {team} team after {lng(dday)}, and their open Lanterns items are being reassigned."
        else:
            s = f"{FULL(r)}'s last day on Lanterns is {lng(dday)}, so their open items are being reassigned."
        DEP_ANNOUNCED[r] = True
        rec(doc, 'event', f"{FULL(r)} leaves Lanterns on {ds(dday)}", r, dday, None, 'planned', TEAM, s, None)
        fact(doc, r, 'part_of', team or 'left the company', dday, s)
        for it in ITEMS.values():
            if it['owner'] == r and it['status_now'] in OPEN:
                q(d + dd(R.randint(1, 3)), 'reassign', it['iid'], window=30)
        for code, P in PROJ.items():
            if P['owner'] == r and P['status'] not in ('done', 'cancelled'):
                q(d + dd(1), 'p_owner', proj=code, window=400, forced=True)
    return s


def project_owner_change(doc, code):
    P, d = PROJ[code], doc.date
    old = P['owner']
    cands = available(d, exclude=[old])
    if R.random() < 0.2:
        cands = [x for x in PARTNERS[P['partner']] if x != old]
    new = pick(cands)
    s = pick([f"{FULL(new)} takes over {code} from {FULL(old)}, effective {lng(d)}.",
              f"Ownership of {code} moves from {FULL(old)} to {FULL(new)} as of {lng(d)}."])
    P['owner'] = new
    P['owners'].append(dict(id=f"OC-{code.replace(' ', '')}-{len(P['owners']) + 1}", owner=new, from_date=ds(d),
                            doc=doc.id, quote=s))
    fact(doc, code, 'owns', new, d, s)
    rec(doc, 'event', f"{FULL(new)} takes over {code} from {FULL(old)}", new, None, None, 'done', code, s, None)
    it = ITEMS[P['final_iid']]
    if it['status_now'] in OPEN:
        hist(it, doc, 'reassigned', f"{old} -> {new}", s, owner=new)
    return s


def project_status(doc, code, data):
    P, d = PROJ[code], doc.date
    st = data['status']
    if P['status'] == 'cancelled':
        return None
    if st == 'in progress':
        s = pick([f"{code} moved from planning to in progress this week.", f"{code} is out of planning and in progress."])
    elif st.startswith('dial-up'):
        s = f"{code} is now serving {data['pct']}% of traffic."
    elif st == 'done':
        s = f"{code} is complete and the remaining work is closed out."
    else:
        s = f"{code} is cancelled because {CANCEL_REASON}."
    P['status'] = st
    fact(doc, code, 'status', st, d, s)
    rec(doc, 'event', f"{code} status: {st}", P['owner'], None, None, 'done', code, s, P['final_iid'])
    fin = ITEMS[P['final_iid']]
    if (data.get('pct') == 100 or (st == 'done' and P['arc'] != 'dialup')) and fin['status_now'] in OPEN:
        hist(fin, doc, 'done', st, s, status_now='done')
    if st == 'cancelled':
        for it in ITEMS.values():
            if it['project'] == code and it['status_now'] in OPEN:
                hist(it, doc, 'status', 'cancelled with the project', s, status_now='cancelled', rstatus='done')
    return s


# ---------------------------------------------------------------- item creation helpers
def create_action(doc, spec, quirk, d=None):
    """spec: owner, kind ('action'|'ask'), addressee, requester, peer, projs. Returns (item, line or quirk tuple)."""
    d = d or doc.date
    owner, kind = spec['owner'], spec.get('kind', 'action')
    addr = spec.get('addressee')
    if kind == 'ask':
        tpls = ASK_T
    elif owner == ME:
        tpls = DANA_OWN_T
    elif addr == ME:
        tpls = DANA_ADDR_T
    else:
        tpls = ACTION_T
    proj, svc, vp, topic = choose(tpls, spec['projs'], p=spec.get('peer'))
    due, raw = due_phrase(d, quirk)
    by = f" by {ds(due)}" if due else ''
    if kind == 'ask':
        rq = spec['requester']
        text = f"{FULL(rq)} asked Dana Okafor to {vp}{by}"
        line = f"- {G(rq)} asked Dana to {vp}{' ' + raw if raw else ''}."
    else:
        text = f"{FULL(owner)} to {vp}{by}"
        line = f"- {G(owner)} to {vp}{' ' + raw if raw else ''}."
    quote = cap(vp) if quirk else line[2:]
    it = new_item(kind, proj, text, owner, doc, quote, due=due, due_raw=raw, addressee=addr,
                  asked=(kind == 'ask'), d=d, topic=topic, requester=spec.get('requester'),
                  layout='quirk' if quirk else 'plain')
    plan_followups(it, d)
    return it, ((G(owner), raw, cap(vp)) if quirk else line)


def quirk_lines(entries):
    def head(g, raw):
        return f"{g} | {raw}" if raw else g
    lines = [head(entries[0][0], entries[0][1])]
    for i, (g, raw, txt) in enumerate(entries):
        nxt = head(entries[i + 1][0], entries[i + 1][1]) if i + 1 < len(entries) else ''
        lines.append(txt + nxt)
    return lines


def create_decision(doc, projs, owner, d=None):
    proj, svc, what, why, qp = choose(DEC_T, projs, ti=2)
    line = f"- {what}, because {why}."
    it = new_item('decision', proj, what, owner, doc, line[2:], d=d, topic=qp, rationale=why)
    return it, line


def create_risk(doc, projs, owner, d=None, style='prose'):
    proj, svc, desc, topic, mit = choose(RISK_T, projs)
    if style == 'prose':
        s = f"{nm(owner)} flagged a risk: {desc}."
    elif style == 'bullet':
        s = f"{cap(desc)} (owner: {FULL(owner)})."
    else:
        s = f"New risk: {desc} ({nm(owner)})"
    it = new_item('risk', proj, cap(desc), owner, doc, s, d=d, topic=topic, mitigation=mit)
    plan_followups(it, d or doc.date)
    return s


def create_blocker(doc, projs, owner, d=None):
    for _ in range(60):
        proj = pick(projs if R.random() < 0.8 else list(PROJ))
        svc = pick(PROJ[proj]['services'])
        topic = f"{svc} {pick(BLOCK_WORK)}"
        if topic_ok(topic):
            break
    dep, res = [x.format(svc=svc, svc2=pick([s for s in ALL_SVCS if s != svc]), pt=PROJ[proj]['partner'])
                for x in pick(BLOCKER_T)]
    s = f"{nm(owner)} is blocked on {dep} for the {topic}."
    it = new_item('blocker', proj, f"{FULL(owner)} is blocked on {dep} for the {topic}", owner, doc, s, d=d,
                  topic=topic, resolution=res)
    plan_followups(it, d or doc.date)
    return s


def deadline_reminders(doc, k=1):
    out = []
    cands = [it for it in ITEMS.values() if it['kind'] == 'deadline' and it.get('campaign') and it['status_now'] == 'open'
             and doc.date < due_of(it) <= doc.date + dd(14)]
    for it in R.sample(cands, min(k, len(cands))):
        s = f"Reminder: the {it['campaign']} deadline for all SDMs is {lng(due_of(it))}."
        hist(it, doc, 'repeated', 'reminder', s)
        out.append('- ' + s)
    return out


# ---------------------------------------------------------------- meetings
MEET_N = [0]


def tz(d):
    return 'PDT' if d < date(2026, 11, 1) else 'PST'


def active_projects(d):
    return [c for c, P in PROJ.items() if P['start'] <= d and P['status'] not in ('done', 'cancelled')] or list(PROJ)


def meeting(doc, title, attendees, projs, specs, n_dec, pred, limit, risk_p=0.2, blocker_p=0.2, nsec=(4, 8),
            ann=None, extra_inserts=(), dec_owner=None):
    d = doc.date
    MEET_N[0] += 1
    quirk = MEET_N[0] % 5 in (1, 3)
    if quirk:
        doc.flags.append('layout_quirk')
    ctx = Ctx(attendees, projs)
    acts = [create_action(doc, s, quirk)[1] for s in specs]
    action_lines = quirk_lines(acts) if (quirk and acts) else list(acts)
    decs = [create_decision(doc, projs, dec_owner or pick(attendees))[1] for _ in range(n_dec)]
    ann = list(ann or [])
    inserts = list(extra_inserts)
    for e in claim(doc, pred, limit):
        s = render_event(doc, e)
        if s is None:
            continue
        if e['ev'] == 'depart':
            ann.append('- ' + s)
        else:
            inserts.append(s)
    team_people = [a for a in attendees if is_team(a) and a != ME] or available(d)
    if R.random() < risk_p:
        inserts.append(create_risk(doc, projs, pick(attendees)))
    if R.random() < blocker_p:
        inserts.append(create_blocker(doc, projs, pick(team_people)))
    if R.random() < 0.5:
        ann += deadline_reminders(doc)
    h, m = pick([(9, 0), (9, 30), (10, 0), (10, 30), (11, 0), (13, 0), (14, 0), (15, 30)])
    dur = 15 if doc.sub == 'standup' else pick([30, 45, 60])
    m2 = m + dur
    t1 = f"{(h - 1) % 12 + 1}:{m:02d} {'AM' if h < 12 else 'PM'}"
    h2 = h + m2 // 60
    t2 = f"{(h2 - 1) % 12 + 1}:{m2 % 60:02d} {'AM' if h2 < 12 else 'PM'}"
    summ = (f"The meeting covered {', '.join(projs[:4])}. " + para(ctx, R.randint(3, 5)))
    lines = ['Source: meeting-summary', f"Id: {rid(24, '0123456789abcdef')}", f"Subject: Meeting summary: {title}",
             'From: Meetings Summary', f"Date: {ds(d)}", '', title,
             f"{WDAYS[d.weekday()]}, {lng(d)}, {d.year} \u00b7 {t1} - {t2} {tz(d)}",
             f"Attendees: {', '.join(FULL(a) for a in attendees)}", '', 'Meeting summary', summ, '',
             'Action Items'] + (action_lines or ['No action items were captured.']) + ['', 'Decisions'] + \
            (decs or ['No decisions were recorded.']) + ['', 'Announcements'] + (ann or ['No announcements.']) + ['']
    lines += sections(ctx, R.randint(*nsec), inserts)
    doc.text = '\n'.join(lines).rstrip() + '\n'
    doc.title = title


def team_specs(d, n, projs, p_addr=0.25, p_dana=0.08):
    specs = []
    for _ in range(n):
        if R.random() < p_dana:
            specs.append(dict(owner=ME, peer=pick(available(d)), projs=projs))
        else:
            specs.append(dict(owner=pick(available(d)), addressee=ME if R.random() < p_addr else None, projs=projs))
    return specs


SPRINT_NO = [40]


def build_standup(doc):
    d = doc.date
    att = [ME] + available(d)
    projs = active_projects(d)
    meeting(doc, 'Lanterns standup', att, projs, team_specs(d, R.randint(1, 3), projs), R.choice([0, 0, 1]),
            team_pred, 5, risk_p=0.12, blocker_p=0.35, nsec=(4, 7))


def build_sprint(doc):
    d = doc.date
    SPRINT_NO[0] += 1
    att = [ME] + available(d) + [PMS[0]]
    projs = active_projects(d)
    meeting(doc, f"Lanterns sprint planning (Sprint {SPRINT_NO[0]})", att, projs, team_specs(d, R.randint(3, 6), projs),
            R.randint(1, 2), team_pred, 4, risk_p=0.3, blocker_p=0.2, nsec=(6, 10))


def build_ops(doc):
    d = doc.date
    leaders = R.sample(LEADERS[:2], R.randint(1, 2))
    att = [ME] + available(d)[:6] + leaders
    projs = active_projects(d)
    specs = team_specs(d, R.randint(2, 4), projs)
    if R.random() < 0.3:
        specs.append(dict(owner=ME, kind='ask', requester=pick(leaders), projs=projs))
    pred = lambda e: team_pred(e) or e['ev'] == 'mitigate'
    meeting(doc, 'Lanterns weekly ops review', att, projs, specs, R.choice([0, 1]), pred, 4, risk_p=0.5,
            blocker_p=0.1, nsec=(5, 9))


ONE_ON_ONE_IDX = [0]


def build_oneonone(doc):
    d = doc.date
    av = available(d)
    r = av[ONE_ON_ONE_IDX[0] % len(av)]
    ONE_ON_ONE_IDX[0] += 1
    projs = [c for c, P in PROJ.items() if P['owner'] == r and P['status'] not in ('done', 'cancelled')]
    projs = projs + R.sample(active_projects(d), min(2, len(active_projects(d))))
    specs = [dict(owner=r, addressee=ME, projs=projs) for _ in range(R.randint(1, 3))]
    specs += [dict(owner=ME, addressee=r, peer=r, projs=projs) for _ in range(R.randint(0, 1))]
    pred = lambda e: ev_owner(e) == r or (ev_owner(e) == ME and ITEMS[e['iid']]['addressee'] == r)
    meeting(doc, f"Dana / {G(r)} 1:1", [ME, r], projs, specs, R.choice([0, 0, 1]), pred, 4, risk_p=0.15,
            blocker_p=0.25, nsec=(4, 6))
    doc.flags.append('one_on_one')


def proj_people(code, d, k_team=3, k_part=2):
    P = PROJ[code]
    team = R.sample(available(d), min(k_team, len(available(d))))
    part = R.sample(PARTNERS[P['partner']], k_part)
    return list(dict.fromkeys([P['owner'], ME] + team + part))


def build_design_review(doc):
    d, code = doc.date, doc.projs[0]
    svc = pick(PROJ[code]['services'])
    att = proj_people(code, d)
    specs = [dict(owner=pick([a for a in att if a != ME and a in PEOPLE and (a not in DEPARTURES or a in available(d))]
                             or available(d)), projs=[code]) for _ in range(R.randint(2, 4))]
    pred = lambda e: ev_proj(e) == code and e['ev'] not in ('p_status',)
    meeting(doc, f"{code} design review: {svc} {pick(['data model', 'rollout plan', 'failure modes', 'API surface', 'capacity model'])}",
            att, [code], specs, R.randint(1, 3), pred, 3, risk_p=0.6, blocker_p=0.15, nsec=(6, 10),
            dec_owner=PROJ[code]['owner'])


def build_sync(doc):
    d, code = doc.date, doc.projs[0]
    att = proj_people(code, d) + [pick(PMS)]
    owners = [a for a in att if a != ME and a not in PMS and (a in ALL_PARTNERS or a in available(d))]
    specs = [dict(owner=pick(owners), projs=[code]) for _ in range(R.randint(2, 5))]
    if R.random() < 0.2:
        specs.append(dict(owner=ME, kind='ask', requester=pick([att[-1]] + PARTNERS[PROJ[code]['partner']][:1]), projs=[code]))
    pred = lambda e: ev_proj(e) == code
    title = f"{code} handover sync" if getattr(doc, 'handover', False) else f"{code} project sync"
    meeting(doc, title, att, [code], specs, R.randint(0, 2), pred, 5, risk_p=0.35, blocker_p=0.3, nsec=(4, 8))


def build_gonogo(doc):
    d, code, pct = doc.date, doc.projs[0], doc.pct
    att = proj_people(code, d, 2, 1) + [LEADERS[0], pick(PMS)]
    owners = [a for a in att if a in available(d) or a in ALL_PARTNERS]
    specs = [dict(owner=pick(owners), projs=[code]) for _ in range(R.randint(1, 3))]
    what = f"Go for the {pct}% dial-up of {code}"
    why = 'the canary and error-rate gates were green for the previous stage' if pct > 10 else 'the launch checklist is complete and the rollback was rehearsed'
    line = f"- {what}, because {why}."
    USED_TOPICS.add(f"the {pct}% dial-up of {code}")
    new_item('decision', code, what, PROJ[code]['owner'], doc, line[2:], topic=f"the {pct}% dial-up of {code}", rationale=why)
    pred = lambda e: ev_proj(e) == code
    meeting(doc, f"{code} go/no-go: {pct}% dial-up", att, [code], specs, 0, pred, 4, risk_p=0.3, blocker_p=0.0,
            nsec=(4, 7), extra_inserts=())
    doc.text = doc.text.replace('Decisions\nNo decisions were recorded.', 'Decisions\n' + line, 1)
    doc.flags.append('go_no_go')


# ---------------------------------------------------------------- mails
def mail_header(doc, subject, frm, to, cc=None):
    lines = ['Source: email', f"Id: {rid(32, '0123456789abcdef')}", f"Subject: {subject}", f"From: {frm}",
             f"To: {to}"]
    if cc:
        lines.append(f"Cc: {cc}")
    lines += [f"Date: {ds(doc.date)}", '']
    return lines


def names(logins):
    return '; '.join(hdr_name(x) for x in dict.fromkeys(logins) if x in PEOPLE)


GROUP_NAMES = ['Lumen storage and platform programs', 'Lumen product and operations programs']


def build_status(doc):
    d = doc.date
    pm = PMS[doc.group]
    codes = [c for i, c in enumerate(PROJ) if i % 2 == doc.group]
    codes = [c for c in codes if PROJ[c]['target'] and PROJ[c]['status'] not in ('done', 'cancelled')]
    owners = [PROJ[c]['owner'] for c in codes]
    ctx = Ctx([pm] + owners + [ME], codes or list(PROJ))
    lines = mail_header(doc, f"Weekly status: {GROUP_NAMES[doc.group]} (week of {md(d - dd(4))})", hdr_name(pm),
                        names([ME, LEADERS[0]] + owners), names(LEADERS[1:2] + [PMS[2]]))
    lines += ['Hi all,', '', para(ctx, R.randint(3, 5)), '']
    for code in codes:
        P = PROJ[code]
        lines.append(f"## {code}")
        prose, done, prog, risks = [], [], [], []
        for e in claim(doc, lambda e: ev_proj(e) == code, 6):
            if e['ev'].startswith('p_') or e['ev'] == 'depart':
                s = render_event(doc, e)
                if s:
                    prose.append(s)
            else:
                s = render_event(doc, e, 'status')
                (done if e['ev'] in ('done', 'campaign_done') else risks if e['ev'] in ('mitigate', 'unblock') else prog).append('- ' + s)
        st_line = f"Owner: {FULL(P['owner'])} | Target: {lng(P['target'])} | Status: {P['status']}"
        lines.append(st_line)
        o_from = P['owners'][-1]['from_date']
        fact(doc, code, 'owns', P['owner'], date.fromisoformat(o_from), st_line)
        fact(doc, code, 'target_date', ds(P['target']), date.fromisoformat(P['targets'][-1]['said_on']), st_line)
        if P['status'] not in ('cancelled', 'done'):
            fact(doc, code, 'status', P['status'], d, st_line)
        lines.append(para(ctx, R.randint(3, 6), inserts=prose))
        touched = {r['iid'] for r in doc.records}
        cands = [it for it in ITEMS.values() if it['project'] == code and it['status_now'] in OPEN
                 and it['kind'] in ('action', 'milestone', 'risk', 'blocker') and it['iid'] not in touched
                 and date.fromisoformat(it['created_date']) >= d - dd(42)]
        for it in R.sample(cands, min(len(cands), R.randint(2, 5))):
            o, t = it['owner'], it['topic']
            if it['kind'] == 'risk':
                s = f"Open risk: {t} ({nm(o)})"
                risks.append('- ' + s)
            elif it['kind'] == 'blocker':
                s = f"Still blocked: {t} ({nm(o)})"
                risks.append('- ' + s)
            else:
                s = f"{cap(t)} ({nm(o)}): due {md(due_of(it))}" if it['due'] else f"{cap(t)} ({nm(o)}): no date yet"
                prog.append('- ' + s)
            if len(s) >= 20:
                hist(it, doc, 'repeated', 'weekly status', s)
        if R.random() < 0.15:
            risks.append('- ' + create_risk(doc, [code], pick([P['owner']] + available(d)[:3]), style='status'))
        for label, blk in [('Completed this week:', done), ('In progress:', prog), ('Risks and blockers:', risks)]:
            if blk:
                lines += [label] + blk
        lines.append('')
    lines += [para(ctx, R.randint(2, 4)), '', 'Thanks,', G(pm)]
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('weekly_status')


ASK_FORMS = [("Hi Dana, can you {vp} {raw}?", "Hi Dana, can you {vp}?"),
             ("Dana, could you {vp} {raw}?", "Dana, could you {vp} when you get a chance?"),
             ("Would you be able to {vp}? We need it {raw}.", "Would you be able to {vp}?"),
             ("Could you please {vp} {raw}?", "Could you please {vp} sometime soon?")]


def ask_sentence(doc, rq, projs, d=None, to=ME, asked=True):
    d = d or doc.date
    proj, svc, vp, topic = choose(ASK_T if asked else ACTION_T, projs)
    due, raw = due_phrase(d)
    f1, f2 = pick(ASK_FORMS)
    if not asked:
        f1, f2 = f"Hi {G(to)}, could you {{vp}} {{raw}}?", f"Hi {G(to)}, could you {{vp}}?"
    s = (f1 if raw else f2).format(vp=vp, raw=raw)
    by = f" by {ds(due)}" if due else ''
    text = f"{FULL(rq)} asked {'Dana Okafor' if asked else FULL(to)} to {vp}{by}"
    it = new_item('ask', proj, text, to, doc, s, due=due, due_raw=raw, asked=asked, d=d, topic=topic,
                  requester=rq, layout='mail')
    plan_followups(it, d)
    return s


def requesters():
    return LEADERS + PMS + [t[0] for t in PARTNERS.values()] + ALL_PARTNERS[1::3]


def build_ask(doc):
    d = doc.date
    rq = pick(requesters())
    projs = active_projects(d)
    ctx = Ctx([rq, ME] + available(d)[:3], projs)
    asks = [ask_sentence(doc, rq, projs) for _ in range(1 if R.random() < 0.8 else 2)]
    t = ITEMS[f"I{len(ITEMS):04d}"]['topic']
    lines = mail_header(doc, pick([cap(t), f"Request: {t}", f"Quick ask on the {t}"]), hdr_name(rq), hdr_name(ME),
                        names(R.sample(available(d), 1) + [pick(PMS)]))
    body = [para(ctx, R.randint(3, 6)), '', ' '.join(asks), '', para(ctx, R.randint(3, 7)), '']
    if R.random() < 0.5:
        body += [para(ctx, R.randint(3, 6)), '']
    lines += [f"Hi Dana,", ''] + body + ['Thanks,', G(rq)]
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('ask')


def ts(d, h=None):
    return f"{ds(d)} {h if h is not None else R.randint(8, 18):02d}:{R.randint(0, 59):02d}"


def build_thread(doc):
    d = doc.date
    projs = active_projects(d)
    got = claim(doc, lambda e: e['ev'] == 'done' and e['iid'] and ITEMS[e['iid']]['kind'] == 'ask'
                and ITEMS[e['iid']]['asked_of_me'], 1)
    if got:
        it = ITEMS[got[0]['iid']]
        rq = it['requester']
        frm, to = ME, rq
        top = ['Hi ' + G(rq) + ',', '', render_event(doc, got[0], 'reply') + ' ' + para(Ctx([rq, ME], [it['project']]), 3),
               '', 'Dana']
        subj = f"Re: {cap(it['topic'])}"
        older = date.fromisoformat(it['created_date'])
        q1 = [f"--- {FULL(rq)} @ {ts(older)}", f"Following up on the {it['topic']}. " + para(Ctx([rq], [it['project']]), 3), '']
        proj0 = it['project']
    else:
        frm = pick(requesters())
        rq, to = frm, ME
        proj0 = pick(projs)
        ctx = Ctx([frm, ME], [proj0])
        body = para(ctx, R.randint(3, 6))
        if R.random() < 0.35:
            body = body + ' ' + ask_sentence(doc, frm, [proj0])
        top = ['Hi Dana,', '', body, '', para(ctx, R.randint(2, 4)), '', G(frm)]
        subj = f"Re: {heading(Ctx([frm], [proj0]))}"
        older = d - dd(R.randint(2, 9))
        q1 = []
    # quoted older message that asks somebody else (not an ask of Dana)
    other = pick([x for x in available(older) + ALL_PARTNERS if x != rq])
    od = max(START, older - dd(R.randint(1, 4)))
    ask_other = ask_sentence(doc, rq, [proj0], d=od, to=other, asked=False)
    q2 = [f"--- {FULL(rq)} @ {ts(od)}", para(Ctx([rq, other], [proj0]), R.randint(2, 4), inserts=[ask_other]), '']
    lines = mail_header(doc, subj, hdr_name(frm), names([to, other]), names([pick(PMS)]))
    lines += top + [''] + q1 + q2
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('quoted_thread')


def build_campaign(doc):
    d = doc.date
    name, vp = CAMPAIGNS[doc.campaign]
    frm = pick([LEADERS[1], LEADERS[3]])
    due = wdate(d + dd(R.randint(14, 40)))
    s = pick([f"All SDMs: please {vp} by {lng(due)}.", f"Every service team must {vp} no later than {lng(due)}.",
              f"SDMs, please make sure your teams {vp} by {lng(due)}."])
    USED_TOPICS.add(name)
    it = new_item('deadline', None, f"All SDMs to {vp} by {ds(due)}", TEAM, doc, s, due=due,
                  due_raw=re.search(r'(by|no later than) [A-Z][a-z]+ \d+', s).group(0), asked=True, topic=name,
                  campaign=name)
    plan_followups(it, d)
    to = [hdr_name(ME)] + [hdr_name(t[0]) for t in PARTNERS.values()] + OTHER_SDMS
    R.shuffle(to)
    ctx = Ctx([frm], list(PROJ))
    lines = mail_header(doc, f"Action required: {name} by {lng(due)}", hdr_name(frm), '; '.join(to),
                        names(LEADERS[:1] + [PMS[2]]))
    lines += ['Hello SDMs,', '', f"This is the {name} campaign for the Lumen organization. " + para(ctx, 3), '', s, '',
              'What counts as complete', f"The campaign tracker marks a team complete once the owner of each service confirms the {name} in the tracker. " + para(ctx, 3),
              '', 'Background', para(ctx, R.randint(4, 7)), '', para(ctx, R.randint(3, 5)), '', 'Thank you,', G(frm)]
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('campaign')


def build_fyi(doc):
    d = doc.date
    frm = pick(requesters())
    projs = R.sample(active_projects(d), min(3, len(active_projects(d))))
    ctx = Ctx([frm, ME] + available(d)[:3], projs)
    lines = mail_header(doc, f"FYI: {heading(ctx)}", hdr_name(frm), names([ME] + available(d)[:2]))
    lines += ['Hi all,', '', 'No action needed on this one; sharing for context.', '']
    for _ in range(R.randint(3, 6)):
        lines += [para(ctx, R.randint(4, 7)), '']
    lines += ['Best,', G(frm)]
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('fyi')


# ---------------------------------------------------------------- tickets
SVC_PROJ = {}
for _c, _x, _d, _svcs, _a, _p in PROJECT_DEFS:
    for _s in _svcs:
        SVC_PROJ.setdefault(_s, _c)


def wl(login, t):
    return f"--- {login} @ {t} (correspondence)"


def ticket_header(doc, subject, frm, status, assignee, extra=()):
    return ['Source: ticket', f"Id: {doc.id[3:]}", f"Subject: {subject}", f"From: {frm}", f"Date: {ds(doc.date)}",
            f"Status: {status}", f"Assignee: {assignee}"] + list(extra) + ['']


def ticket_promise(doc, owner, tpls, projs, d):
    proj, svc, vp, topic = choose(tpls, projs)
    due, raw = due_phrase(d)
    s = f"I'll {vp} {raw}." if raw else f"I'll {vp}."
    if len(s) < 20:
        s = f"I'll {vp} as the next step."
    it = new_item('action', proj, f"{FULL(owner)} to {vp}{' by ' + ds(due) if due else ''}", owner, doc, s, due=due,
                  due_raw=raw, d=d, topic=topic, layout='worklog')
    return it


def build_tk_campaign(doc):
    d = doc.date
    ctype, cvp, pvp, crit = pick(TICKET_CAMPAIGNS)
    for _ in range(80):
        svc = pick(ALL_SVCS)
        topic = f"{ctype.lower()} campaign for {svc}"
        if topic_ok(topic):
            break
    proj = SVC_PROJ[svc]
    assignee = pick(available(d))
    due = d + dd(R.randint(14, 45))
    cvp, pvp, crit = cvp.format(svc=svc), pvp.format(svc=svc), crit.format(svc=svc)
    req = f"Complete by {ds(due)}: {cvp}."
    dl = new_item('deadline', proj, f"{cap(cvp)} by {ds(due)}", assignee, doc, req, due=due, due_raw=f"by {ds(due)}",
                  topic=topic, layout='ticket')
    ctx = Ctx([assignee], [proj])
    log = [wl('lumen-compliance-bot', ts(d, 7)), f"This ticket was created automatically by the {ctype.lower()} campaign. " + para(ctx, 2, tpl=WL_T), '']
    t1 = d + dd(R.randint(1, 6))
    status = 'Assigned'
    if t1 <= END:
        vp_, topic_ = pvp, f"{ctype.lower()} first step for {svc}"
        USED_TOPICS.add(topic_)
        pdue, raw = due_phrase(t1)
        s = f"I'll {vp_} {raw}." if raw else f"I'll {vp_} first."
        pr = new_item('action', proj, f"{FULL(assignee)} to {vp_}{' by ' + ds(pdue) if pdue else ''}", assignee, doc, s,
                      due=pdue, due_raw=raw, d=t1, topic=topic_, layout='worklog')
        log += [wl(assignee, ts(t1)), s + ' ' + para(ctx, R.randint(2, 4), tpl=WL_T), '']
        status = 'Work In Progress'
        t2 = (pdue or t1 + dd(5)) + dd(R.randint(-2, 6))
        if R.random() < 0.72 and t2 <= END and t2 > t1:
            s2 = f"Finished: the {topic_} is complete and the resolution criteria are met, resolving."
            log += [wl(assignee, ts(t2)), s2 + ' ' + para(ctx, 2, tpl=WL_T), '']
            hist(pr, doc, 'done', 'completed', s2, d=t2, status_now='done')
            hist(dl, doc, 'done', 'resolved', s2, d=t2, status_now='done')
            status = 'Resolved'
        elif R.random() < 0.3 and t1 + dd(10) <= END:
            t3 = t1 + dd(R.randint(6, 10))
            nd = due + dd(R.randint(7, 21))
            s3 = f"Requesting an ECD extension from {ds(due)} to {ds(nd)} because the gamma stage is frozen."
            log += [wl(assignee, ts(t3)), s3 + ' ' + para(ctx, 2, tpl=WL_T), '']
            hist(dl, doc, 'due_moved', f"{ds(due)} -> {ds(nd)}", s3, d=t3, due=ds(nd))
    lines = ticket_header(doc, f"[Campaign] {ctype}: {cvp}", 'Lumen Compliance Automation', status, assignee,
                          [f"ECD: {ds(due_of(dl))}"])
    lines += ['Description', f"{ctype} campaign item for {svc}. " + para(ctx, R.randint(3, 5)), '', req, '',
              'Resolution criteria', crit, '', 'Worklog'] + log
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('campaign_ticket')


def build_tk_ops(doc):
    d = doc.date
    code = pick(active_projects(d))
    svc = pick(PROJ[code]['services'])
    oncall = pick(available(d))
    reporter = pick(['lumen-alarms'] + ALL_PARTNERS[:8])
    ctx = Ctx([oncall, ME] + PARTNERS[PROJ[code]['partner']][:2], [code])
    title = pick(OPS_ISSUES).format(svc=svc)
    log, t, open_items = [], d, []
    log += [wl(oncall, ts(t)), 'Taking a look. ' + para(ctx, R.randint(2, 4), tpl=WL_T), '']
    for k in range(R.randint(1, 2)):
        t = t + dd(R.randint(0, 2))
        if t > END:
            break
        it = ticket_promise(doc, oncall, TICKET_ACTION_T, [code], t)
        log += [wl(oncall, ts(t)), para(ctx, R.randint(2, 3), inserts=[it['history'][0]['quote']], tpl=WL_T), '']
        open_items.append(it)
    ask = None
    if R.random() < 0.2 and t <= END:
        rq = pick(PARTNERS[PROJ[code]['partner']][:2] + LEADERS[:2])
        proj, s2, vp, topic = choose(ASK_T, [code])
        due, raw = due_phrase(t)
        s = f"@dokafor can you {vp} {raw}?" if raw else f"@dokafor can you {vp}?"
        ask = new_item('ask', proj, f"{FULL(rq)} asked Dana Okafor to {vp}{' by ' + ds(due) if due else ''}", ME, doc, s,
                       due=due, due_raw=raw, asked=True, d=t, topic=topic, requester=rq, layout='worklog')
        log += [wl(rq, ts(t)), para(ctx, 2, inserts=[s], tpl=WL_T), '']
        tt = t + dd(R.randint(1, 5))
        if R.random() < 0.6 and tt <= END:
            s3 = f"Done: the {topic} is taken care of."
            log += [wl(ME, ts(tt)), s3 + ' ' + para(ctx, 2, tpl=WL_T), '']
            hist(ask, doc, 'done', 'completed', s3, d=tt, status_now='done')
        else:
            plan_followups(ask, t)
    resolved = True
    for it in open_items:
        tt = (due_of(it) or t + dd(4)) + dd(R.randint(-2, 3))
        r = R.random()
        if r < 0.5 and t < tt <= END:
            s = f"The {it['topic']} is done."
            log += [wl(it['owner'], ts(tt)), s + ' ' + para(ctx, 2, tpl=WL_T), '']
            hist(it, doc, 'done', 'completed', s, d=tt, status_now='done')
        else:
            resolved = False
            if r < 0.8:
                plan_followups(it, date.fromisoformat(it['created_date']))
    status = 'Resolved' if resolved and (not ask or ask['status_now'] == 'done') else pick(['Work In Progress', 'Pending'])
    lines = ticket_header(doc, title, reporter, status, oncall, [f"Severity: {pick([2, 3, 3, 4])}"])
    lines += ['Description', para(ctx, R.randint(4, 6)), '', 'Impact', para(ctx, R.randint(2, 4), tpl=WL_T), '', 'Worklog'] + log
    doc.text = '\n'.join(lines) + '\n'
    doc.flags.append('ops_ticket')


# ---------------------------------------------------------------- design docs
ROLES = ['request routing', 'metadata storage', 'caching', 'batch processing', 'audit records', 'alarm routing',
         'model serving', 'deployment orchestration', 'client access', 'traffic shaping']
REPLACES = {'Kiln': ('beaconstore', 'vaultline', 'beaconstore replaces vaultline as the Lumen metadata store.'),
            'Sunset Gate': ('lumen-api v2', 'lumen-api v1', 'The lumen-api v2 endpoints replace the v1 API for every caller.'),
            'Nightjar': ('nightjar-bot', 'the manual paging spreadsheet', 'nightjar-bot replaces the manual paging spreadsheet the on-call uses today.'),
            'Clearwater': ('canary-runner', 'the per-team canary scripts', 'canary-runner replaces the per-team canary scripts in every pipeline.')}
REQ_T = ['{svc} keeps serving reads during {sit}.', 'Every change to {svc} can be rolled back within one deployment.',
         '{svc} emits a metric for {c}.', 'The design works within the current {svc} quota.',
         'Operators can see {c} behavior for {svc} on one dashboard.', '{svc} tolerates the loss of one availability zone.',
         'Customer data handled by {svc} follows the retention policy.', 'Latency for {svc} stays within the published p99 target.']
OQ_T = ['How should {svc} treat {c} during {sit}?', 'Is {c} in {svc} worth measuring separately from {c2}?',
        'Which team owns the {svc} runbooks once {proj} is complete?', 'Does {svc2} need its own view of {c}?',
        'What is the right sampling rate for {svc} traces?']


def relation_facts(doc, code, k):
    P = PROJ[code]
    out = []
    for svc in R.sample(P['services'], min(k, len(P['services']))):
        kind = pick(['uses', 'part_of', 'depends_on'])
        if kind == 'uses':
            s = f"{code} uses {svc} for {pick(ROLES)}."
            fact(doc, code, 'uses', svc, doc.date, s)
        elif kind == 'part_of':
            s = f"{svc} is part of the {code} scope."
            fact(doc, svc, 'part_of', code, doc.date, s)
        else:
            o = pick([x for x in ALL_SVCS if x != svc])
            s = f"{svc} depends on {o} for {pick(ROLES)}."
            fact(doc, svc, 'depends_on', o, doc.date, s)
        out.append(s)
    return out


def table_decisions(doc, code, n, d0):
    rows = []
    for _ in range(n):
        dday = max(START, d0 - dd(R.randint(0, 14)))
        owner = pick([PROJ[code]['owner']] + available(dday)[:3])
        proj, svc, what, why, qp = choose(DEC_T, [code], ti=2)
        row = f"| {ds(dday)} | {what} | {FULL(owner)} | {why} |"
        new_item('decision', proj, what, owner, doc, row, d=dday, topic=qp, rationale=why)
        rows.append(row)
    return ['| Date | Decision | Owner | Rationale |', '|---|---|---|---|'] + rows


def milestone_rows(doc, code, n, lo, hi):
    rows = []
    if hi <= lo + dd(7):
        return rows
    used = {it.get('mname') for it in ITEMS.values() if it['project'] == code}
    only = {'Model offline evaluation passed': ('Augur',), 'Partner sandbox live': ('Bridgewell',),
            'Region ready for traffic': ('Farfield',), 'Backfill complete': ('Kiln', 'Lethe', 'Thrift'),
            'Client migration complete': ('Sunset Gate', 'Kiln', 'Bridgewell')}
    names_ = [m for m in MILESTONE_NAMES if m not in used and code in only.get(m, (code,))]
    for mname in R.sample(names_, min(n, len(names_))):
        dday = wdate(lo + dd(R.randint(0, (hi - lo).days)))
        owner = pick([PROJ[code]['owner']] + available(doc.date)[:3] + PARTNERS[PROJ[code]['partner']][:1])
        row = f"| {mname} | {FULL(owner)} | {ds(dday)} |"
        topic = f"{code} {mname.lower()} milestone"
        USED_TOPICS.add(topic)
        it = new_item('milestone', code, f"{code}: {mname} by {ds(dday)}", owner, doc, row, due=dday, due_raw=ds(dday),
                      topic=topic, mname=mname)
        plan_followups(it, doc.date)
        rows.append((dday, row))
    return [r for _, r in sorted(rows)]


def design_text(doc, title, author, status, blocks):
    lines = ['Source: design-doc', f"Id: {doc.id}", f"Subject: {title}", f"From: {hdr_name(author)}",
             f"Date: {ds(doc.date)}", f"Status: {status}", '', f"# {title}", '']
    for h, body in blocks:
        lines.append(f"## {h}")
        lines += body + ['']
    doc.text = '\n'.join(lines) + '\n'
    doc.title = title


def build_projdoc(doc):
    code = doc.projs[0]
    P, d = PROJ[code], doc.date
    owner = P['owner']
    P['design_doc'] = doc.id
    P['target'] = P['T0']
    ctx = Ctx([owner, ME] + available(d)[:3] + PARTNERS[P['partner']][:2], [code])
    s_own = f"{code} is owned by {FULL(owner)}."
    s_tgt = f"The target date for {code} is {lng(P['T0'])}."
    s_st = f"{code} is in planning as of {lng(d)}."
    P['owners'].append(dict(id=f"OC-{code.replace(' ', '')}-1", owner=owner, from_date=ds(d), doc=doc.id, quote=s_own))
    P['targets'].append(dict(id=f"TD-{code.replace(' ', '')}-1", date=ds(P['T0']), said_on=ds(d), doc=doc.id,
                             reason='initial plan', quote=s_tgt))
    fact(doc, code, 'owns', owner, d, s_own)
    fact(doc, code, 'target_date', ds(P['T0']), d, s_tgt)
    fact(doc, code, 'status', 'planning', d, s_st)
    rel = relation_facts(doc, code, 3)
    if code in REPLACES:
        a, b, s = REPLACES[code]
        fact(doc, a, 'replaces', b, d, s)
        rel.append(s)
    final_name = '100% of traffic' if P['arc'] == 'dialup' else 'Project complete'
    frow = f"| {final_name} | {FULL(owner)} | {ds(P['T0'])} |"
    fin = new_item('milestone', code, f"{code} {'at 100% of traffic' if P['arc'] == 'dialup' else 'complete'} by {ds(P['T0'])}",
                   owner, doc, frow, due=P['T0'], due_raw=ds(P['T0']), topic=f"{code} completion", mname=final_name,
                   final=True)
    USED_TOPICS.add(f"{code} completion")
    P['final_iid'] = fin['iid']
    mrows = milestone_rows(doc, code, R.randint(2, 4), d + dd(14), P['T0'] - dd(7))
    risks = [create_risk(doc, [code], pick([owner] + available(d)[:3]), style='bullet') for _ in range(R.randint(2, 3))]
    blocks = [('Summary', [f"{P['description']} {s_own} {s_tgt} {s_st} " + para(ctx, R.randint(3, 5))]),
              ('Background', [para(ctx, R.randint(6, 9)), '', para(ctx, R.randint(6, 9))]),
              ('Architecture', [para(ctx, R.randint(5, 8), inserts=rel), '', para(ctx, R.randint(5, 8))]),
              ('Requirements', [f"R{i + 1}. " + t.format(svc=pick(P['services']), sit=pick(SITUATIONS), c=pick(CONCEPTS))
                                for i, t in enumerate(R.sample(REQ_T, 6))])]
    for _ in range(R.randint(3, 5)):
        blocks.append((heading(ctx), [para(ctx, R.randint(6, 9)) for _ in range(R.randint(2, 4))]))
    blocks += [('Alternatives considered', [para(ctx, R.randint(5, 8)), '', para(ctx, R.randint(4, 7))]),
               ('Decision log', table_decisions(doc, code, R.randint(2, 4), d)),
               ('Open questions', ['- ' + t.format(svc=pick(P['services']), svc2=pick(ALL_SVCS), c=pick(CONCEPTS),
                                                  c2=pick(CONCEPTS), sit=pick(SITUATIONS), proj=code)
                                   for t in R.sample(OQ_T, 3)]),
               ('Risks', ['- ' + r for r in risks]),
               ('Milestones', ['| Milestone | Owner | Date |', '|---|---|---|'] + mrows + [frow]),
               ('Appendix: operational notes', [para(ctx, R.randint(5, 8)), '', para(ctx, R.randint(5, 8))])]
    design_text(doc, f"{code}: {P['kind']} design", owner, 'Approved', blocks)
    doc.flags.append('project_design')


def build_compdoc(doc):
    code = doc.projs[0]
    P, d = PROJ[code], doc.date
    svc = pick(P['services'])
    author = pick(available(d) + PARTNERS[P['partner']][:2])
    ctx = Ctx([author, P['owner'], ME] + available(d)[:3], [code])
    rel = relation_facts(doc, code, 2)
    risks = [create_risk(doc, [code], pick([author, P['owner']]), style='bullet') for _ in range(R.randint(1, 3))]
    hi = min(P['target'] or P['final'], END + dd(40)) - dd(5)
    mrows = milestone_rows(doc, code, R.randint(0, 2), d + dd(10), hi)
    blocks = [('Summary', [f"This document describes the {svc} part of {code}. " + para(ctx, R.randint(3, 5))]),
              ('Context', [para(ctx, R.randint(5, 8), inserts=rel), '', para(ctx, R.randint(5, 8))]),
              ('Requirements', [f"R{i + 1}. " + t.format(svc=svc, sit=pick(SITUATIONS), c=pick(CONCEPTS))
                                for i, t in enumerate(R.sample(REQ_T, 5))])]
    for _ in range(R.randint(3, 6)):
        blocks.append((heading(ctx), [para(ctx, R.randint(6, 9)) for _ in range(R.randint(2, 4))]))
    blocks += [('Decision log', table_decisions(doc, code, R.randint(2, 4), d)),
               ('Open questions', ['- ' + t.format(svc=svc, svc2=pick(ALL_SVCS), c=pick(CONCEPTS), c2=pick(CONCEPTS),
                                                  sit=pick(SITUATIONS), proj=code) for t in R.sample(OQ_T, 2)]),
               ('Risks', ['- ' + r for r in risks])]
    if mrows:
        blocks.append(('Milestones', ['| Milestone | Owner | Date |', '|---|---|---|'] + mrows))
    design_text(doc, f"{code}: {svc} {pick(['data model', 'rollout', 'failure handling', 'capacity', 'interfaces'])} design",
                author, pick(['Draft', 'In review', 'Approved']), blocks)
    doc.flags.append('component_design')


# ---------------------------------------------------------------- simulation and output
BUILDERS = {'standup': build_standup, 'sprint': build_sprint, 'ops': build_ops, 'oneonone': build_oneonone,
            'design_review': build_design_review, 'sync': build_sync, 'gonogo': build_gonogo, 'status': build_status,
            'ask': build_ask, 'thread': build_thread, 'campaign': build_campaign, 'fyi': build_fyi,
            'tk_campaign': build_tk_campaign, 'tk_ops': build_tk_ops, 'projdoc': build_projdoc, 'compdoc': build_compdoc}
ITEM_FIELDS = ['iid', 'kind', 'project', 'text', 'owner', 'created_owner', 'addressee', 'asked_of_me', 'due', 'due_raw', 'created_doc',
               'created_date', 'status_now', 'history', 'topic', 'requester', 'rationale', 'campaign', 'layout']


def simulate():
    plan_projects()
    docs = build_schedule()
    for doc in docs:
        if doc.sub in ('design_review', 'sync', 'compdoc') and PROJ[doc.projs[0]]['target'] is None:
            doc.projs = [c for c in active_projects(doc.date) if PROJ[c]['target']][:1] or doc.projs
        BUILDERS[doc.sub](doc)
        for r in doc.records + doc.facts:
            assert r['quote'] in doc.text, (doc.id, doc.sub, r['quote'])
    return docs


def write_outputs(docs):
    os.makedirs(DOCS_DIR, exist_ok=True)
    for f in os.listdir(DOCS_DIR):
        if f.endswith('.md'):
            os.remove(os.path.join(DOCS_DIR, f))
    manifest = {}
    for doc in docs:
        fn = f"docs/{doc.id}.md"
        with open(os.path.join(OUT, fn), 'w') as fh:
            fh.write(doc.text)
        manifest[doc.id] = dict(file=fn, type=doc.typ, date=ds(doc.date), flags=[doc.sub] + doc.flags)
    items = []
    for it in ITEMS.values():
        items.append({k: it.get(k) for k in ITEM_FIELDS})
    world = dict(
        me=ME, team=[ME] + REPORTS,
        people=[dict(p, **({'departs': ds(DEPARTURES[p['login']][0]), 'departure': DEPARTURES[p['login']][1]}
                           if p['login'] in DEPARTURES else {})) for p in PEOPLE.values()],
        projects=[dict(code=c, kind=P['kind'], description=P['description'], services=P['services'],
                       partner_team=P['partner'], start=ds(P['start']), design_doc=P['design_doc'],
                       owner_now=P['owner'], target_now=ds(P['target']), status_now=P['status'],
                       final_milestone_iid=P['final_iid']) for c, P in PROJ.items()])
    timeline = [dict(project=c, owners=P['owners'], target_dates=P['targets']) for c, P in PROJ.items()]
    records = [r for doc in docs for r in doc.records]
    facts = [f for doc in docs for f in doc.facts]
    gt = dict(world=world, items=items, projects_timeline=timeline, records=records, facts=facts)
    with open(os.path.join(OUT, 'manifest.json'), 'w') as fh:
        json.dump(manifest, fh, indent=1)
    with open(os.path.join(OUT, 'ground_truth.json'), 'w') as fh:
        json.dump(gt, fh, indent=1)
    return gt, manifest


# ---------------------------------------------------------------- questions (computed from the ground truth)
def gi(it, **extra):
    h0, hl = it['history'][0], it['history'][-1]
    g = dict(iid=it['iid'], text=it['text'], owner=it['owner'], due=it['due'], status=it['status_now'],
             doc=h0['doc'], quote=h0['quote'])
    if hl is not h0:
        g['latest_doc'], g['latest_quote'], g['latest_event'] = hl['doc'], hl['quote'], hl['event']
    g.update(extra)
    return g


def pick_variant(items, variants):
    """variants: (question, scope note, predicate). First variant with 5..30 matches, else the closest."""
    best = None
    for qt, note, pr in variants:
        sub = [i for i in items if pr(i)]
        if 5 <= len(sub) <= 30:
            return qt, note, sub
        score = abs(len(sub) - 17)
        if best is None or score < best[0]:
            best = (score, qt, note, sub)
    return best[1:]


def narrow(items, steps):
    label = ''
    for lab, pr in steps:
        if len(items) <= 30:
            break
        it2 = [i for i in items if pr(i)]
        if len(it2) >= 5:
            items, label = it2, label + lab
    return items, label


def cdate(it):
    return date.fromisoformat(it['created_date'])


def make_questions(docs):
    its = list(ITEMS.values())
    byid = {d.id: d for d in docs}
    Q = []

    def agg(cat, qtext, items, notes, **extra):
        Q.append(dict(id=f"SAG{len([x for x in Q if x['id'].startswith('SAG')]) + 1:02d}", cat=cat, q=qtext,
                      gold=f"{len(items)} items", gold_items=items, notes=notes, **extra))

    def single(cat, qtext, gold, quotes, docs_, notes, **extra):
        for qq in quotes:
            check_quote(qq)
        Q.append(dict(id=f"SSI{len([x for x in Q if x['id'].startswith('SSI')]) + 1:02d}", cat=cat, q=qtext, gold=gold,
                      quotes=quotes, docs=docs_, notes=notes, **extra))

    live = lambda i: i['status_now'] in OPEN and i['kind'] != 'decision'
    # SAG01 open asks of Dana with due dates
    a = sorted([i for i in its if i['kind'] == 'ask' and i['asked_of_me'] and live(i) and i['due']], key=lambda i: i['due'])
    agg('my_open_asks', "What do people still need from me, and when is each request due?", [gi(i) for i in a],
        "Open asks of Dana (kind=ask, asked_of_me) that carry a due date, as of 2026-12-12. Org campaign deadlines are a separate question (SAG15).")
    # SAG02 due in the next two weeks
    a = sorted([i for i in its if live(i) and i['due'] and '2026-12-12' <= i['due'] <= '2026-12-26'], key=lambda i: i['due'])
    lab = ''
    agg('due_window', f"What is due{lab or ' across all teams'} between December 12 and December 26?", [gi(i) for i in a],
        f"Every open item (any kind except decisions){lab or ', any owner,'} whose current due date falls in 2026-12-12..2026-12-26.")
    # SAG03 overdue
    base = [i for i in its if live(i) and i['due'] and i['due'] < '2026-12-12']
    q_, n_, a = pick_variant(base, [
        ("Which open items are overdue?", "all owners", lambda i: True),
        ("Which open Lanterns items are overdue?", "owner on Lanterns (Dana or a report)", lambda i: is_team(i['owner'])),
        ("Which open Lanterns items came due in the last month and are still not done?", "owner on Lanterns, due 2026-11-12..2026-12-11",
         lambda i: is_team(i['owner']) and i['due'] >= '2026-11-12'),
        ("Which open Lanterns items came due in the last two weeks and are still not done?", "owner on Lanterns, due 2026-11-28..2026-12-11",
         lambda i: is_team(i['owner']) and i['due'] >= '2026-11-28'),
        ("Which open Lanterns items came due in the last week and are still not done?", "owner on Lanterns, due 2026-12-05..2026-12-11",
         lambda i: is_team(i['owner']) and i['due'] >= '2026-12-05')])
    agg('overdue', q_, [gi(i) for i in sorted(a, key=lambda i: i['due'])],
        f"Open items (open/reassigned/blocked) with a current due date before 2026-12-12; scope: {n_}.")
    # SAG04/05 owner changes
    by_changes = sorted(PROJ, key=lambda c: (-len(PROJ[c]['owners']), c))
    oc_used = by_changes[:2]
    for c in oc_used:
        P = PROJ[c]
        items = [dict(iid=o['id'], text=f"{FULL(o['owner'])} owns {c} from {o['from_date']}", owner=o['owner'], due=None,
                      status='current' if k == len(P['owners']) - 1 else 'past', doc=o['doc'], quote=o['quote'])
                 for k, o in enumerate(P['owners'])]
        agg('owner_history', f"Who has owned {c} over time, and when did it change hands?", items,
            "First entry is the initial owner from the project design doc; the rest are handovers.")
    # SAG06 slips
    sl = []
    for c, P in PROJ.items():
        if len(P['targets']) > 1:
            t0, t1 = P['targets'][0], P['targets'][-1]
            days = (date.fromisoformat(t1['date']) - date.fromisoformat(t0['date'])).days
            g = gi(ITEMS[P['final_iid']], project=c, first_target=t0['date'], last_target=t1['date'], slip_days=days,
                   slips=len(P['targets']) - 1)
            g['doc'], g['quote'] = t1['doc'], t1['quote']
            sl.append(g)
    agg('slips', "Which projects slipped their target date, and by how much?", sl,
        "One entry per project whose target moved; slip_days = last target minus first target. Item is the project's final milestone.")
    # SAG07 target dates of a project
    td = sorted(PROJ, key=lambda c: (-len(PROJ[c]['targets']), c))
    c = td[0]
    agg('target_history', f"What target dates has {c} had, and why did each change?",
        [dict(iid=t['id'], text=f"{c} target {t['date']} (said {t['said_on']}): {t['reason']}", owner=None, due=t['date'],
              status='current' if k == len(PROJ[c]['targets']) - 1 else 'superseded', doc=t['doc'], quote=t['quote'])
         for k, t in enumerate(PROJ[c]['targets'])], "Initial target from the design doc, then each slip with its reason.")
    td_used = [c]
    # SAG08 open risks, SAG09 open blockers
    for kind, st, cat, qt in [('risk', ('open', 'reassigned'), 'open_risks', 'Which risks are still open across our projects'),
                              ('blocker', ('blocked', 'reassigned'), 'open_blockers', 'What is still blocked')]:
        base = [i for i in its if i['kind'] == kind and i['status_now'] in st]
        vs = [(qt + '?', 'all', lambda i: True)]
        for x in [date(2026, 9, 1), date(2026, 10, 1), date(2026, 11, 1), date(2026, 11, 15)]:
            vs.append((f"{qt}, counting only {kind}s raised since {lng(x)}?", f"raised on or after {ds(x)}",
                       (lambda x: lambda i: cdate(i) >= x)(x)))
        q_, n_, a = pick_variant(base, vs)
        agg(cat, q_, [gi(i) for i in sorted(a, key=lambda i: i['created_date'])],
            f"{kind} items not mitigated/unblocked/cancelled as of 2026-12-12; scope: {n_}.")
    # SAG10-12 what each of three reports owes Dana
    owes = {r: [i for i in its if i['owner'] == r and i['addressee'] == ME and live(i)] for r in REPORTS
            if r not in DEPARTURES}
    top = sorted(owes, key=lambda r: (-len(owes[r]), r))[:3]
    for r in top:
        agg('owes_me', f"What does {G(r)} still owe me?", [gi(i) for i in sorted(owes[r], key=lambda i: i['created_date'])],
            f"Open items owned by {r} with addressee dokafor (things to send/share/give Dana).")
    # SAG13/14 decisions since 10-01 about a project
    decs = {c: [i for i in its if i['kind'] == 'decision' and i['project'] == c and i['created_date'] >= '2026-10-01'] for c in PROJ}
    dtop = sorted(decs, key=lambda c: (-len(decs[c]), c))[:2]
    for c in dtop:
        agg('decisions_quarter', f"What did we decide about {c} this quarter, and why?",
            [gi(i, rationale=i['rationale']) for i in sorted(decs[c], key=lambda i: i['created_date'])],
            "Decisions dated on or after 2026-10-01.")
    # SAG15 org campaign deadlines this quarter
    a = sorted([i for i in its if i['kind'] == 'deadline' and i.get('campaign') and '2026-10-01' <= i['due'] <= '2026-12-31'],
               key=lambda i: i['due'])
    agg('org_deadlines', "What org-wide deadlines do SDMs have this quarter, and has Lanterns met them?", [gi(i) for i in a],
        "Campaign mails to all SDMs with a deadline in 2026-10-01..2026-12-31; status done = Lanterns reported completion.")

    # ---------------- single-item questions
    def quotes_of(it, events=None):
        hs = [h for h in it['history'] if events is None or h['event'] in events]
        return [h['quote'] for h in hs][:3], list(dict.fromkeys(h['doc'] for h in hs))[:3]

    c = [x for x in by_changes if x not in oc_used][0]
    P = PROJ[c]
    o = P['owners'][-1]
    single('owner_now', f"Who is running {c} these days?", f"{FULL(o['owner'])} ({o['owner']}), since {o['from_date']}",
           [o['quote']], [o['doc']], f"{len(P['owners'])} owners over the period.")
    ra = [i for i in its if i['kind'] == 'action' and i['status_now'] == 'reassigned']
    it = sorted(ra, key=lambda i: i['iid'])[len(ra) // 2]
    qs, dcs = quotes_of(it, ('created', 'reassigned'))
    single('owner_now', f"Who is on the {it['topic']} now?", f"{FULL(it['owner'])} ({it['owner']}); open, due {it['due']}",
           qs, dcs, "Item was reassigned; the current owner differs from the original one.", iid=it['iid'])
    pool = [i for i in its if i['kind'] == 'action' and i['status_now'] == 'open' and i['due'] and i['layout'] == 'plain'
            and i['due'] >= '2026-11-20']
    for it in R.sample(pool, 2):
        qs, dcs = quotes_of(it, ('created', 'due_moved'))
        single('due_owner', f"When is the {it['topic']} due, and who is on it?", f"{it['due']}, {FULL(it['owner'])} ({it['owner']})",
               qs, dcs, f"due_raw: {it['due_raw']}", iid=it['iid'])
    asks = [i for i in its if i['kind'] == 'ask' and i['asked_of_me'] and i['requester']]
    cnt = {}
    for i in asks:
        cnt[(i['requester'], i['created_date'][:7])] = cnt.get((i['requester'], i['created_date'][:7]), 0) + 1
    pool = [i for i in asks if cnt[(i['requester'], i['created_date'][:7])] == 1 and i['due']]
    for it in R.sample(pool, 2):
        mo = MONTHS[int(it['created_date'][5:7]) - 1]
        qs, dcs = quotes_of(it)
        single('asked_me', f"What did {G(it['requester'])} ask me for in {mo}, and by when?",
               f"{it['text']} (status {it['status_now']})", qs, dcs, f"Requester {it['requester']}; due_raw {it['due_raw']}.",
               iid=it['iid'])
    pool = [i for i in its if i['kind'] == 'decision' and not i['topic'].startswith('the ') or False]
    pool = [i for i in its if i['kind'] == 'decision' and '% dial-up' not in i['topic']]
    for it in R.sample(pool, 2):
        qs, dcs = quotes_of(it)
        single('decision_why', f"What did we decide about {it['topic']}, and why?", f"{it['text']}, because {it['rationale']}.",
               qs, dcs, f"Decided {it['created_date']} ({it['project']}).", iid=it['iid'])
    pool = [i for i in its if i['kind'] == 'risk']
    for it in R.sample([i for i in pool if i['status_now'] == 'mitigated'], 1) + R.sample([i for i in pool if i['status_now'] == 'open'], 1):
        qs, dcs = quotes_of(it, ('created', 'status'))
        g = f"{it['text']}. Status: {it['status_now']}" + (f" ({it['mitigation']})." if it['status_now'] == 'mitigated' else '.')
        single('risk', f"What is the risk around the {it['topic'].replace(' ', ' ', 1)} on {it['project']}, and where does it stand?",
               g, qs, dcs, f"Owner {it['owner']}.", iid=it['iid'])
    cands = [c for c in td if c not in td_used and len(PROJ[c]['targets']) >= 2][:2]
    for c in cands:
        T = PROJ[c]['targets']
        single('date_moved', f"How has the {c} target date moved over time?",
               ' -> '.join(f"{t['date']} (said {t['said_on']}, {t['reason']})" for t in T),
               [t['quote'] for t in T[1:4]], [t['doc'] for t in T[1:4]], f"{len(T) - 1} slips.")
    pool = [i for i in its if i['kind'] == 'action' and any(h['event'] == 'due_moved' for h in i['history'])]
    it = R.choice(pool)
    qs, dcs = quotes_of(it, ('created', 'due_moved'))
    moves = [h['detail'] for h in it['history'] if h['event'] == 'due_moved']
    single('date_moved', f"How did the due date for the {it['topic']} change?",
           f"Originally due per '{it['due_raw']}', moved {'; '.join(moves)}; now {it['status_now']}.", qs, dcs, '', iid=it['iid'])
    # layout-quirk lists
    qdocs = []
    for doc in docs:
        if 'layout_quirk' not in doc.flags:
            continue
        mine = [i for i in its if i['created_doc'] == doc.id and i.get('layout') == 'quirk']
        by = {}
        for i in mine:
            by.setdefault(i['owner'], []).append(i)
        for o, lst in by.items():
            if 2 <= len(lst) <= 3 and len(mine) >= 4 and o in PEOPLE:
                qdocs.append((doc, o, lst))
    for doc, o, lst in R.sample(qdocs, 2):
        single('quirk_list', f"In the {doc.title} on {lng(doc.date)}, which action items were assigned to {G(o)}?",
               '; '.join(f"{i['text']} (due_raw {i['due_raw']})" for i in lst), [i['history'][0]['quote'] for i in lst],
               [doc.id], "Action-item block uses the 'Owner | Due' line before each item with items glued to the next owner name.",
               gold_items=[gi(i) for i in lst])
    return Q


def main():
    os.umask(0o077)
    os.makedirs(DOCS_DIR, exist_ok=True)
    docs = simulate()
    gt, manifest = write_outputs(docs)
    Q = make_questions(docs)
    with open(os.path.join(OUT, 'questions.json'), 'w') as fh:
        json.dump(Q, fh, indent=1)
    print(f"docs={len(docs)} bytes={sum(len(d.text.encode()) for d in docs)} items={len(ITEMS)} "
          f"records={len(gt['records'])} facts={len(gt['facts'])} questions={len(Q)}")


if __name__ == '__main__':
    main()
