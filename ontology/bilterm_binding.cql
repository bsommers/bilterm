// ============================================================================
// Tier 4: OpenCypher binding for the bilterm domain ontology (Neo4j 5 syntax).
// 1. Constraints for live-graph nodes.  2. Class hierarchy nodes (tiers 1-3),
// so a graph consumer can walk any instance up to BFO Entity.
// 3. Mapping of instance labels and relationship types to ontology terms.
// The bilterm exporter (plan phase OG7) emits MERGE statements in section 4 form.
// ============================================================================

// --- 1. Constraints -----------------------------------------------------------
CREATE CONSTRAINT bilterm_iri IF NOT EXISTS FOR (n:BiltermEntity) REQUIRE n.iri IS UNIQUE;
CREATE CONSTRAINT bilterm_pane_key IF NOT EXISTS FOR (p:Pane) REQUIRE p.pane_key IS UNIQUE;
CREATE CONSTRAINT bilterm_group_path IF NOT EXISTS FOR (g:AgentGroup) REQUIRE (g.grouping_session, g.path) IS UNIQUE;
CREATE CONSTRAINT bilterm_class_iri IF NOT EXISTS FOR (c:OntologyClass) REQUIRE c.iri IS UNIQUE;

// --- 2. Class hierarchy (tier noted on each node) -----------------------------
UNWIND [
  ['http://purl.obolibrary.org/obo/BFO_0000001', 'Entity', 1, null],
  ['http://purl.obolibrary.org/obo/BFO_0000002', 'Continuant', 1, 'http://purl.obolibrary.org/obo/BFO_0000001'],
  ['http://purl.obolibrary.org/obo/BFO_0000003', 'Occurrent', 1, 'http://purl.obolibrary.org/obo/BFO_0000001'],
  ['http://purl.obolibrary.org/obo/BFO_0000004', 'IndependentContinuant', 1, 'http://purl.obolibrary.org/obo/BFO_0000002'],
  ['http://purl.obolibrary.org/obo/BFO_0000040', 'MaterialEntity', 1, 'http://purl.obolibrary.org/obo/BFO_0000004'],
  ['http://purl.obolibrary.org/obo/BFO_0000020', 'SpecificallyDependentContinuant', 1, 'http://purl.obolibrary.org/obo/BFO_0000002'],
  ['http://purl.obolibrary.org/obo/BFO_0000031', 'GenericallyDependentContinuant', 1, 'http://purl.obolibrary.org/obo/BFO_0000002'],
  ['http://purl.obolibrary.org/obo/BFO_0000019', 'Quality', 1, 'http://purl.obolibrary.org/obo/BFO_0000020'],
  ['http://purl.obolibrary.org/obo/BFO_0000017', 'RealizableEntity', 1, 'http://purl.obolibrary.org/obo/BFO_0000020'],
  ['http://purl.obolibrary.org/obo/BFO_0000023', 'Role', 1, 'http://purl.obolibrary.org/obo/BFO_0000017'],
  ['http://purl.obolibrary.org/obo/BFO_0000015', 'Process', 1, 'http://purl.obolibrary.org/obo/BFO_0000003'],
  ['http://purl.obolibrary.org/obo/BFO_0000035', 'ProcessBoundary', 1, 'http://purl.obolibrary.org/obo/BFO_0000003'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/Artifact', 'Artifact', 2, 'http://purl.obolibrary.org/obo/BFO_0000040'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/SoftwareSystem', 'SoftwareSystem', 2, 'http://www.ontologyrepository.com/CommonCoreOntologies/Artifact'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/InformationBearingArtifact', 'InformationBearingArtifact', 2, 'http://purl.obolibrary.org/obo/BFO_0000040'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/Agent', 'Agent', 2, 'http://purl.obolibrary.org/obo/BFO_0000040'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/Person', 'Person', 2, 'http://www.ontologyrepository.com/CommonCoreOntologies/Agent'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/AutonomousSoftwareAgent', 'AutonomousSoftwareAgent', 2, 'http://www.ontologyrepository.com/CommonCoreOntologies/Agent'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/AgentRole', 'AgentRole', 2, 'http://purl.obolibrary.org/obo/BFO_0000023'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/Quality', 'CCOQuality', 2, 'http://purl.obolibrary.org/obo/BFO_0000019'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/Act', 'Act', 2, 'http://purl.obolibrary.org/obo/BFO_0000015'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/AutomatedProcess', 'AutomatedProcess', 2, 'http://purl.obolibrary.org/obo/BFO_0000015'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/ProcessStep', 'ProcessStep', 2, 'http://purl.obolibrary.org/obo/BFO_0000015'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/InformationContentEntity', 'InformationContentEntity', 2, 'http://purl.obolibrary.org/obo/BFO_0000031'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/DirectiveInformationContentEntity', 'DirectiveICE', 2, 'http://www.ontologyrepository.com/CommonCoreOntologies/InformationContentEntity'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/DescriptiveInformationContentEntity', 'DescriptiveICE', 2, 'http://www.ontologyrepository.com/CommonCoreOntologies/InformationContentEntity'],
  ['http://www.ontologyrepository.com/CommonCoreOntologies/DesignativeInformationContentEntity', 'DesignativeICE', 2, 'http://www.ontologyrepository.com/CommonCoreOntologies/InformationContentEntity'],
  ['https://w3id.org/bilterm/onto#RuntimeArtifact', 'RuntimeArtifact', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/Artifact'],
  ['https://w3id.org/bilterm/onto#BiltermDaemon', 'BiltermDaemon', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/SoftwareSystem'],
  ['https://w3id.org/bilterm/onto#Workspace', 'Workspace', 3, 'https://w3id.org/bilterm/onto#RuntimeArtifact'],
  ['https://w3id.org/bilterm/onto#Session', 'Session', 3, 'https://w3id.org/bilterm/onto#RuntimeArtifact'],
  ['https://w3id.org/bilterm/onto#Window', 'Window', 3, 'https://w3id.org/bilterm/onto#RuntimeArtifact'],
  ['https://w3id.org/bilterm/onto#Pane', 'Pane', 3, 'https://w3id.org/bilterm/onto#RuntimeArtifact'],
  ['https://w3id.org/bilterm/onto#PseudoTerminal', 'PseudoTerminal', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/Artifact'],
  ['https://w3id.org/bilterm/onto#AIAgent', 'AIAgent', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/AutonomousSoftwareAgent'],
  ['https://w3id.org/bilterm/onto#AgentGroup', 'AgentGroup', 3, 'http://purl.obolibrary.org/obo/BFO_0000040'],
  ['https://w3id.org/bilterm/onto#Team', 'Team', 3, 'https://w3id.org/bilterm/onto#AgentGroup'],
  ['https://w3id.org/bilterm/onto#AgentGroupingSession', 'AgentGroupingSession', 3, 'https://w3id.org/bilterm/onto#AgentGroup'],
  ['https://w3id.org/bilterm/onto#TeamRole', 'TeamRole', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/AgentRole'],
  ['https://w3id.org/bilterm/onto#LeadRole', 'LeadRole', 3, 'https://w3id.org/bilterm/onto#TeamRole'],
  ['https://w3id.org/bilterm/onto#WorkerRole', 'WorkerRole', 3, 'https://w3id.org/bilterm/onto#TeamRole'],
  ['https://w3id.org/bilterm/onto#ReviewerRole', 'ReviewerRole', 3, 'https://w3id.org/bilterm/onto#TeamRole'],
  ['https://w3id.org/bilterm/onto#ObserverRole', 'ObserverRole', 3, 'https://w3id.org/bilterm/onto#TeamRole'],
  ['https://w3id.org/bilterm/onto#AgentActivityQuality', 'AgentActivityQuality', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/Quality'],
  ['https://w3id.org/bilterm/onto#TerminalProcess', 'TerminalProcess', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/AutomatedProcess'],
  ['https://w3id.org/bilterm/onto#AgentStateTransition', 'AgentStateTransition', 3, 'http://purl.obolibrary.org/obo/BFO_0000035'],
  ['https://w3id.org/bilterm/onto#PaneKey', 'PaneKey', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DesignativeInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#Coordinate', 'Coordinate', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DesignativeInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#MembershipSelector', 'MembershipSelector', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DesignativeInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#Action', 'Action', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DirectiveInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#TeamCharter', 'TeamCharter', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DirectiveInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#FanoutPlan', 'FanoutPlan', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DirectiveInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#AgentEventRecord', 'AgentEventRecord', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/DescriptiveInformationContentEntity'],
  ['https://w3id.org/bilterm/onto#AgentMailMessage', 'AgentMailMessage', 3, 'http://www.ontologyrepository.com/CommonCoreOntologies/InformationContentEntity']
] AS row
MERGE (c:OntologyClass {iri: row[0]})
  SET c.name = row[1], c.tier = row[2]
WITH c, row
WHERE row[3] IS NOT NULL
MERGE (p:OntologyClass {iri: row[3]})
MERGE (c)-[:SUBCLASS_OF]->(p);

// --- 3. Instance mapping (labels -> classes, relationship types -> properties) --
// Node label            ontology class                   key property
// :Pane                 bilterm:Pane                     pane_key
// :PseudoTerminal       bilterm:PseudoTerminal           iri
// :AIAgent              bilterm:AIAgent                  iri (agent name in .name)
// :AgentGroup           bilterm:AgentGroup               (grouping_session, path)
// :Team                 bilterm:Team (also :AgentGroup)  (grouping_session, path)
// :GroupingSession      bilterm:AgentGroupingSession     (also :AgentGroup, path = '')
// :Role                 bilterm:TeamRole subclasses      iri, .role in lead|worker|reviewer|observer
// :Selector             bilterm:MembershipSelector       iri
// :Daemon               bilterm:BiltermDaemon            iri
//
// Relationship          ontology property
// [:HAS_SUBGROUP]       bilterm:hasSubgroup  (tree: at most one incoming per group)
// [:HAS_MEMBER]         bilterm:hasMemberPane
// [:HAS_SELECTOR]       bilterm:hasMembershipSelector
// [:ROLE_IN]            bilterm:roleInTeam
// [:INHERES_IN]         cco:inheres_in
// [:HOSTS_AGENT]        bilterm:hostsAgent
// [:HAS_PTY]            bilterm:hasPseudoTerminal
// [:GROUPING_SESSION_OF] bilterm:groupingSessionOf
// [:INSTANCE_OF]        rdf:type (to :OntologyClass)

// --- 4. Example instance load (matches examples/grouping-session.example.ttl) ---
MERGE (d:BiltermEntity:Daemon {iri: 'urn:bilterm:3f9a0c1d2e4b5a67:daemon'})
MERGE (gs:BiltermEntity:AgentGroup:GroupingSession {iri: 'urn:bilterm:3f9a0c1d2e4b5a67:group:default', grouping_session: 'default', path: ''})
MERGE (dev:BiltermEntity:AgentGroup {iri: 'urn:bilterm:3f9a0c1d2e4b5a67:group:default/bilterm-dev', grouping_session: 'default', path: 'bilterm-dev'})
MERGE (cb1:BiltermEntity:AgentGroup:Team {iri: 'urn:bilterm:3f9a0c1d2e4b5a67:group:default/bilterm-dev/cb1', grouping_session: 'default', path: 'bilterm-dev/cb1'})
MERGE (p1:BiltermEntity:Pane {iri: 'urn:bilterm:3f9a0c1d2e4b5a67:pane:1.11', pane_key: '3f9a0c1d2e4b5a67.1.11'})
MERGE (lead:BiltermEntity:Role {iri: 'urn:bilterm:3f9a0c1d2e4b5a67:role:bilterm-dev/cb1/1.11/lead', role: 'lead'})
MERGE (gs)-[:GROUPING_SESSION_OF]->(d)
MERGE (gs)-[:HAS_SUBGROUP]->(dev)
MERGE (dev)-[:HAS_SUBGROUP]->(cb1)
MERGE (cb1)-[:HAS_MEMBER]->(p1)
MERGE (lead)-[:ROLE_IN]->(cb1)
MERGE (lead)-[:INHERES_IN]->(p1)
WITH cb1, lead
MATCH (tc:OntologyClass {iri: 'https://w3id.org/bilterm/onto#Team'}), (lc:OntologyClass {iri: 'https://w3id.org/bilterm/onto#LeadRole'})
MERGE (cb1)-[:INSTANCE_OF]->(tc)
MERGE (lead)-[:INSTANCE_OF]->(lc);

// --- 5. Checks a consumer can run -----------------------------------------------
// Cycle check (must return no rows):
//   MATCH (g:AgentGroup)-[:HAS_SUBGROUP*1..]->(g) RETURN g.path;
// Exactly one lead per team (must return no rows):
//   MATCH (t:Team) OPTIONAL MATCH (r:Role {role: 'lead'})-[:ROLE_IN]->(t)
//   WITH t, count(r) AS leads WHERE leads <> 1 RETURN t.path, leads;
// Rooting check (every class reaches BFO Entity):
//   MATCH (c:OntologyClass) WHERE NOT (c)-[:SUBCLASS_OF*0..]->(:OntologyClass {name: 'Entity'}) RETURN c.iri;
