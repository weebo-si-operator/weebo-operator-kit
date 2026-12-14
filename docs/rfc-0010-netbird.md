# RFC 0010 — NetBird, et l'opérateur weebo-netbird

- **Dépôts :** weebo5 (déploiement actuel : `1.argo/helm/vpn`,
  `1.helm/netbird`, `1.helm/netbird-exit-node`, `1.argo/terra/vpn`),
  `weebo-netbird` (nouvel opérateur, généré depuis le template de ce kit).
  La RFC vit ici, comme la RFC 0001 (Stalwart).
- **Base :** weebo-operator-kit v0.36.0 (template `templates/operator`,
  socle « workload géré » v0.17, `drift`, `secretTargets`, `allow_list`,
  `SecretStore::read` et écritures Vault fusionnées depuis v0.36.0),
  NetBird v0.84.1 (2026-12-01, serveur combiné `netbirdio/netbird-server`,
  IdP embarqué Dex sous `/oauth2`), dashboard v2.100.0, provider Terraform
  `netbirdio/netbird` 0.0.10 (celui de weebo5), OpenBao (`mv`).
- **Statut :** Draft. Auteurs : batleforc. Créée le 2026-12-04, non
  décidée. Le spike (phase 0) et le premier périmètre, importer compris,
  sont implémentés et publiés : `weebo-netbird` v0.3.0 (2026-12-14, kit
  v0.38.0, NetBird 0.84 et 0.85). Un test live contre `netbird-server`
  0.84.1 et 0.85.1 les vérifie (voir *Constats du spike*). L'opérateur
  n'est déployé nulle part : la migration de weebo5 est écrite et répétée
  en local, pas lancée. Ce qui n'est pas marqué « vérifié » vient encore de
  la spec OpenAPI et du code Go au tag `v0.84.1`.
- **Releases :** v0.1.0 à v0.3.0 publiées (mode externe, objets de weebo5,
  importer, NetBird 0.85). Restent, sans numéro fixé, les lots de *Plan
  d'implémentation* : kinds restants, routing peers, mode géré. Le kit a reçu `SecretStore::read` et la
  fusion des chemins Vault (v0.36.0), demandés par D14 et D27.
- **Numéro :** 0010, à la suite des RFC de weebo-si (0001 à 0009), que
  celles du kit partagent.

## Résumé

NetBird tourne aujourd'hui dans weebo5 sous trois formes qui ne se parlent
pas :

- **Le serveur** est déployé par le chart maison `1.helm/netbird`, piloté
  par l'Application `netbird-app`. C'est le serveur combiné en SQLite, avec
  un IdP embarqué.
- **La configuration** est un Job Terraform PostSync (`terra-job-vpn`) qui
  applique `terra-map/*.tf` avec un PAT lu dans Vault
  (`mv/vpn/config#TERRAFORM_TOKEN`). Il écrit aussi les setup keys dans
  Vault.
- **Les exit nodes** viennent d'un chart à part (`netbird-exit-node`), qui
  lit sa setup key dans Vault au démarrage.

On crée **weebo-netbird**, un opérateur généré depuis le template du kit,
qui porte les deux premières en CR déclaratifs, puis la troisième.

1. **Mode externe** : il pilote une instance NetBird existante par son API
   REST. Il couvre tout ce que fait le Terraform actuel, plus ce que
   l'API self-hosted expose et que weebo5 n'utilise pas encore.
2. **Mode géré** (`spec.managed`) : il déploie lui-même NetBird (serveur
   combiné, dashboard, Services, Ingress, secrets cryptographiques) et
   **bootstrappe** l'instance. Il crée le compte et le premier
   propriétaire par `POST /api/setup`, puis son propre utilisateur de
   service et son PAT, sans aucune étape manuelle.

La migration de weebo5 est progressive : une famille d'objets à la fois,
reprise par l'importer (`import-pending`, `terraform state rm`), sans
recréer ce qui existe. Le Job Terraform disparaît à la fin. Le mode géré
arrive en dernier, d'abord sur un cluster de test, puis sur weebo5 par
reprise des volumes et des clés existants.

## Motivation

### Aujourd'hui

- **Terraform en Job PostSync, sans boucle.** La dérive n'est corrigée qu'à
  la prochaine synchro Argo de `terra-vpn`, et un échec n'est visible que
  dans les logs du Job. L'état Terraform vit sur un PVC (`terra-job-vpn`) :
  le perdre, c'est perdre le lien entre le code et les IDs NetBird.
- **Ce qui est appliqué n'est pas lisible depuis le dossier.** Seuls les
  fichiers listés dans `kustomization.yaml` entrent dans la ConfigMap.
  `lab-machine.tf` est un brouillon hors liste (groupe `lab-machines`,
  routes séparées v4/v6) : il n'existe pas dans NetBird. La migration ne
  part que des fichiers listés.
- **Un PAT humain, large et sans rotation.** `TERRAFORM_TOKEN` est un PAT
  admin posé à la main dans Vault. Personne ne le renouvelle, et son
  expiration (365 jours au plus) cassera le Job sans prévenir.
- **Les groupes de base ne sont que lus.** `weebo_admin` et `weebo_user`
  sont des `data` Terraform, créés par la propagation des groupes JWT
  d'Authentik. Rien ne vérifie qu'ils existent avant d'y attacher routes
  et policies.
- **Le serveur est un chart recopié.** `1.helm/netbird` reprend un chart
  public, adapté au serveur combiné. Le bootstrap (premier compte, premier
  PAT, IdP Authentik) a été fait à la main une fois. Le Readme le dit
  « facile à reconstruire », mais en pratique reconstruire veut dire refaire
  ces étapes à la main, puis relancer Terraform.
- **Les setup keys passent par Terraform puis Vault**, avec quatre chemins
  sans owner (`mv/exit-node-base/vpn-exit-node`, `mv/reserved/…`,
  `mv/reserved-lab/…`, `mv/risym/vpn`). Celui de rift-ci est en plus
  recopié à la main dans un secret GitHub.

### Une fois en place

- Chaque objet NetBird est un CR, avec `Ready` et sa raison :
  `kubectl get netbirdpolicies -A`.
- Une réconciliation sans changement ne fait que des lectures :
  `weebo_netbird_remote_writes_total{cause="drift"}` reste à 0 au repos.
  Une modification faite dans le dashboard est corrigée au passage
  suivant, et l'Event `DriftCorrected` la signale.
- Les setup keys sont publiées par `secretTargets` (Vault ou Secret), avec
  un owner, une rotation par annotation et une politique de chemin.
- Le PAT de l'opérateur est celui d'un utilisateur de service dédié, que
  l'opérateur renouvelle lui-même avant son expiration.
- En mode géré, `kubectl apply` d'une instance et des CR suffit à monter un
  NetBird complet, joignable, avec Authentik comme IdP. C'est aussi la
  procédure de reprise après sinistre.
- Le Job Terraform, sa ConfigMap, son PVC et `TERRAFORM_TOKEN` sont
  supprimés.

C'est ce qu'on vérifiera au passage en `Implemented`.

### Objectifs et non-objectifs

| Objectif | Non-objectif |
| --- | --- |
| Tous les objets de configuration de l'API self-hosted (voir *Couverture de l'API*) | Les API Cloud (`x-cloud-only` : billing, MSP, EDR, SCIM, event streaming) |
| Reprise sans recréation de ce que Terraform a créé (importer) | Gérer les peers des utilisateurs (ils s'enregistrent eux-mêmes) au-delà de leurs réglages |
| Setup keys et PAT publiés par `secretTargets` | Remplacer l'opérateur officiel NetBird pour exposer des workloads dans le maillage (sidecars, `ClusterProxy`) |
| Mode géré : déploiement, secrets, bootstrap, upgrade de version | HA du serveur (réservée à l'édition Enterprise : Redis + NATS) |
| Exit nodes / routing peers déployés par l'opérateur (v0.3) | `netbird_scim` et les autres intégrations Cloud |
| Toutes les ressources du provider Terraform, sauf `scim` : reverse proxy en v0.5, Agent Network en v0.6 | Les endpoints `x-experimental` (Jobs) |
| Conventions du kit, sans le modifier | Lire les CR d'un autre opérateur (`AuthentikApplication`…) : c'est la brique de liaison (RFC 0002) |

## Explication pour l'exploitant

### Mode externe (phases 1 à 3)

L'instance pointe le NetBird existant :

```yaml
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdInstance
metadata:
  name: weebo5
spec:
  url: http://netbird-management.vpn.svc.cluster.local   # API en clair dans le cluster
  tokenSecretRef: {namespace: vpn, name: netbird-operator-token, key: token}
  secretStore:
    backend: vault
    vault: {address: https://vault.vault:8200, mount: mv, pathPrefix: "", kubernetesAuthRole: netbird-operator}
```

Le PAT de départ vient d'un utilisateur de service `weebo-netbird-operator`
créé une fois, à la main ou par le Job de jeton (D12). Ensuite, l'opérateur
le renouvelle lui-même (D11).

Les objets de weebo5 s'écrivent ainsi. Exemple : `rift-ci.tf` traduit en
CR, posés dans le namespace de l'app (`s3`) :

```yaml
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdGroup              # cluster-scoped
metadata: {name: rift-ci}
---
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdGroup
metadata: {name: rift-s3}
---
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdSetupKey
metadata: {name: rift-ci, namespace: s3}
spec:
  type: Reusable
  ephemeral: true
  expiresIn: 0                  # jamais
  autoGroups: [{name: rift-ci}]
  secretTargets:
    - backend: vault
      path: risym/vpn
      key: NETBIRD_SETUP_KEY
---
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdNetwork
metadata: {name: rift-s3, namespace: s3}
spec:
  description: RustFS S3 API, for the Rift of Sym release workflow
  resources:
    - name: rustfs-svc
      address: rustfs-svc.s3.svc.cluster.local
      groups: [{name: rift-s3}]
  routers:
    - peerGroups: [{name: exit-node-base}]
      masquerade: true
---
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdPolicy
metadata: {name: rift-ci, namespace: s3}
spec:
  displayName: Rift CI to S3
  rules:
    - name: rift-ci-s3
      protocol: Tcp
      ports: ["9000"]
      sources: [{name: rift-ci}]
      destinations: [{name: rift-s3}]
```

Une `NetbirdNamespacePolicy` dit quel namespace peut viser quels groupes.
`s3` peut attacher `rift-ci`, `rift-s3` et `exit-node-base` (pour le
router), mais jamais `weebo_admin` (D7).

### Mode géré (phase 4)

```yaml
apiVersion: netbird.weebo.io/v1alpha1
kind: NetbirdLocalInstance
metadata: {name: netbird, namespace: vpn}
spec:
  managed:
    version: 0.84.1               # serveur ; dashboard à la version testée correspondante
    domain: vpn.batleforc.fr
    owner:
      email: admin@batleforc.fr   # premier propriétaire, local à l'IdP embarqué
    store: {engine: Sqlite, persistence: {size: 1Gi}}
    stun: {service: {type: LoadBalancer, annotations: {...}}}
    ingress: {className: traefik, tls: {secretName: vpn-certificate}}
    trustedProxies: [10.244.0.0/16, fd00:10:244::/56]
  attachNamespaces: {from: All}
  secretStore: {...}
```

L'opérateur :

1. génère, une fois et jamais plus, la clé de chiffrement du store, le
   secret du relay et la clé des cookies de session. Il les écrit dans le
   Secret `netbird-keys`, en `create_only` (D15) ;
2. rend `config.yaml` (Secret nommé par hash), déploie `netbird-server`
   (1 réplique, `Recreate`, PVC) et le dashboard, avec leurs Services
   (HTTP, gRPC h2c, STUN UDP, métriques) et une NetworkPolicy ;
3. attend le healthcheck, puis bootstrappe par le Service interne, avant
   de créer l'Ingress (D16) : `POST /api/setup` → PAT du propriétaire →
   utilisateur de service `weebo-netbird-operator` → son PAT → Secret
   `netbird-operator-token` → révocation du PAT du propriétaire ;
4. publie l'Ingress. L'instance passe `Ready`, et tous les autres CR qui
   la visent se réconcilient.

Le mot de passe du propriétaire est généré et publié par `secretTargets`
(compte de secours). Authentik arrive ensuite comme un CR
`NetbirdIdentityProvider` ordinaire.

## Design

### Compatibilité avec weebo-operator-kit

Comme la RFC 0001, **rien n'est réinventé à côté du kit**. Le dépôt est
généré par `task template:render` / `cargo generate --tag v0.34.x
templates/operator` (`product = Netbird`, groupe `netbird.weebo.io`).

| Convention du kit | Application ici |
| --- | --- |
| `NetbirdInstance` (cluster) + `NetbirdLocalInstance` (namespacé, `sharedWith`, jeton labellé `instance-token`) | Gardées telles que le template les génère. Le mode géré n'existe que sur la locale (D2). |
| `InstanceRef`, `status.instance` (`BoundInstance`), `InstanceBindingChanged` | Sur chaque kind lié à une instance. |
| `ObjectRef {name}` (même namespace, ou cluster-wide vers un kind cluster-scoped) | `NetbirdGroup` et `NetbirdPostureCheck` sont cluster-scoped, puisque tout le monde les référence (D3). Tout le reste est namespacé. |
| `*NamespacePolicy` + moteur `allow_list` | `NetbirdNamespacePolicy`, dimension `groups` (D7). |
| `secretTargets`, `emit::write_all`, check-and-set Vault, owner, `pathGrants`, `rotate-secret` | Pour `NetbirdSetupKey`, `NetbirdAccessToken` et le propriétaire en mode géré. Repris de forgejo. `pathGrants` est utile pour les chemins hérités (`reserved/…`, `risym/vpn`), voir D14. |
| Annotations `force-orphan`, `allow-disruptive-update`, `rotate-secret`, `import-pending`, `previous-owner` | Toutes, sous `netbird.weebo.io/`. |
| Lire, comparer, n'écrire que la dérive (`drift`, `same_set`), `DriftCorrected`, `remote_writes_total` | Champ par champ. Le `PUT` NetBird remplace l'objet entier : on n'écrit que si un champ possédé diffère, mais on envoie alors l'objet complet (D9). |
| Jamais d'adoption par nom ; reprise par l'importer + `RemoteObjectClaimed` | Repris de forgejo : crate `importer`, binaire `weebo-netbird-importer`. |
| Finalizer, `deletionPolicy: Delete \| Orphan` | Sur tous les kinds distants. `Orphan` par défaut pour `NetbirdAccountSettings` (singleton, jamais supprimé). |
| Socle « workload géré » (v0.17) : `OwnedObjects`, `KubeOwnedObjects`, `hashed_name`, `network_policy`, `restricted_pod_security`, `pod_safety`, `LocalInstances`, `AttachNamespaces` | Le mode géré et `NetbirdRoutingPeer` s'appuient dessus, comme batlehub, angos et notify. |
| Runtime, chart `weebo-operator-lib`, `tasks/*.yaml`, `checks.yml`/`publish.yml`, `cog.toml`, `@weebo/operator-docs`, `weebo-kit-perf` | Consommés par tag. Chart `oci://ghcr.io/weebo-si-operator/charts/weebo-netbird`. |

weebo-netbird est le cinquième opérateur à déployer son produit. Il
devient un client naturel de « la variante gérée du template » (`plan.md`,
*À faire*), sans l'attendre.

### Décisions

| # | Décision | Pourquoi |
| --- | --- | --- |
| D1 | Client REST écrit à la main (`reqwest`), types générés par nous et non par un générateur OpenAPI | La spec est en `info.version: 0.0.1`, sans préfixe `/v1`, et ses champs changent entre les releases. On ne type que les champs possédés, et un test de contrat par endpoint, contre l'image, fige le comportement. |
| D2 | Mode géré sur `NetbirdLocalInstance` uniquement, avec `spec.external` (url + jeton) XOR `spec.managed` (règle CEL) | Les objets déployés vivent dans le namespace de l'instance, comme pour batlehub et angos. `attachNamespaces` (kit v0.17) ouvre l'instance aux autres namespaces. weebo5 démarre en mode externe sur une `NetbirdInstance` cluster, puis passe sur la locale gérée (phase 4). |
| D3 | `NetbirdGroup` et `NetbirdPostureCheck` cluster-scoped, le reste namespacé | `ObjectRef` ne traverse pas les namespaces, et un groupe est référencé par des policies, des routes et des clés de tous les namespaces. NetBird fait respecter l'unicité de ces deux noms (`AlreadyExists`), ce qui en fait aussi les seuls noms sûrs pour une référence `external`. Vérifié : un nom pris à la création donne `409`, mais un `PUT` qui **renomme** vers un nom pris est accepté. L'opérateur refuse donc ce renommage lui-même. |
| D4 | Une référence de groupe vaut `{name}` (un `NetbirdGroup`) ou `{external: <nom NetBird>}` (lecture seule, résolu en ID à chaque passage) | `weebo_admin` et `weebo_user` sont créés par la propagation des groupes JWT d'Authentik. Les déclarer en `NetbirdGroup` créerait une course avec l'IdP. Un groupe externe absent donne `GroupNotFound`, non bloquant, avec un nouvel essai. |
| D5 | Lecture par `status.remoteId`, jamais par nom ; sans `remoteId`, création | Règle du kit. Seuls les groupes et les posture checks ont un nom unique côté serveur, donc pour le reste une adoption par nom n'est même pas possible proprement. |
| D6 | `NetbirdNetwork` porte ses `resources[]` et `routers[]` dans sa spec ; `status.resources[]`/`status.routers[]` gardent les IDs | Les deux n'ont de sens que dans un réseau, et c'est le schéma de weebo5 (un réseau, une ressource, un router). Les clés de diff sont le `name` de la ressource et l'index (ou le `name` optionnel) du router. Un kind séparé reste possible plus tard sans casser le schéma. |
| D7 | `NetbirdNamespacePolicy`, dimension `groups` : les groupes qu'un namespace peut référencer en `autoGroups`, `peerGroups`, `destinations` ou `groups` de distribution. Les `sources` d'une policy sont libres. | Le vrai privilège dans NetBird est d'**entrer** dans un groupe (setup key, router) ou d'**exposer** un groupe. Un namespace qui pourrait poser `autoGroups: [weebo_admin]` donnerait aux peers de sa clé l'accès à tout. |
| D8 | Les règles d'une policy sont embarquées (`rules[]`) et comparées comme une liste ordonnée par `name` | L'API n'a pas d'endpoint de règle, et `PUT /policies/{id}` remplace `rules` en bloc. |
| D9 | L'opérateur ne possède que les champs qu'il expose ; au `PUT`, les autres sont relus et renvoyés tels quels | Le `PUT` est un remplacement complet, avec des champs requis. Sans relecture, un champ non exposé (par exemple `skip_auto_apply` d'une route) serait remis à zéro. |
| D10 | Setup key : seuls `autoGroups` et `revoked: true` se mettent à jour. Tout autre changement (`type`, `ephemeral`, `expiresIn`, `usageLimit`, `allowExtraDnsLabels`, ou une dé-révocation) est une mise à jour disruptive : sans `allow-disruptive-update`, `DisruptiveUpdateRefused` ; avec, création d'une nouvelle clé, réécriture des cibles, puis **suppression** de l'ancienne. | Vérifié : le `PUT` n'applique que `revoked` et `auto_groups`, et dé-révoquer répond `422`. La valeur n'est renvoyée qu'à la création, donc toute recréation est aussi une rotation. On supprime l'ancienne clé plutôt que de la révoquer, pour ne pas laisser de clé morte dans le compte. |
| D11 | Le PAT de l'opérateur est renouvelé à 30 jours de son expiration (durée 365 jours) : création, écriture du Secret, suppression de l'ancien, Event `TokenRotated` | PAT de 365 jours au plus, sans mise à jour. Seul l'opérateur écrit ce Secret en mode géré. Condition `TokenExpiringSoon` dès 14 jours restants si le renouvellement échoue. Vérifié : un utilisateur de service crée et supprime ses propres PAT. `GET /users/current` lui répond `403` : l'opérateur se retrouve par son nom dans `GET /users`, et le jeton en usage est celui au `last_used` le plus récent. |
| D12 | En mode externe, le jeton de départ vient du schéma du Job de jeton de forgejo (RFC 0001, D17), ou d'un PAT posé à la main dans un Secret | Le premier PAT d'un serveur existant ne peut pas venir de l'opérateur. Ensuite, D11 prend le relais. |
| D13 | Version contrôlée par `GET /api/instance/version` contre une plage testée (constante de l'opérateur) ; hors plage : `UnsupportedNetbirdVersion`, bloquant | L'API n'a pas de garantie de stabilité (D1). |
| D14 | Import d'une setup key **sans rotation** quand sa valeur existe déjà dans la cible. Pour un chemin Vault sans owner, l'importer enregistre le CR comme owner avec `owner-keys` limité **à la seule clé reprise** (`set_owner(path, Some((owner, {clé})))`, kit v0.36.0). Pour un Secret Kubernetes, il pose le label `managed-by` et l'owner. La valeur n'est jamais réécrite. Pas de valeur : refus, sauf avec `--rotate`. Une rotation n'a lieu que sur `rotate-secret`, ou quand la valeur est perdue (voir D26). | NetBird ne rend la valeur qu'à la création : la seule copie est celle de Vault, et la garder évite de redémarrer les exit nodes et de recopier le secret GitHub de rift-ci. Depuis le kit v0.36.0, une écriture Vault fusionne dans le chemin au lieu de le remplacer : déclarer seulement la clé reprise garde les autres clés écrites par Terraform. Un chemin qui a déjà un autre owner est refusé. `pathGrants` ouvre les chemins hors `<ns>/` (`reserved/…`, `risym/vpn`). Implémenté et vérifié en live (Secret Kubernetes) ; Vault n'est couvert que par wiremock. |
| D15 | Mode géré : `encryptionKey` (store) et `authSecret` (relay) viennent d'un Secret fourni (`keysSecretRef`) ou sont générés une seule fois (`create_only`). Ils ne sont jamais régénérés, et leur Secret porte `force-orphan` par défaut. L'opérateur refuse de démarrer un serveur sans `encryptionKey` épinglée (`KeysMissing`). | Voir *La clé de chiffrement*. Le serveur combiné qui ne reçoit pas de clé en génère une **à chaque démarrage**, avec un simple avertissement, et casse au redémarrage suivant. |
| D26 | Valeur d'une setup key perdue (cible vidée, alors que la clé existe dans NetBird) : recréation de la clé, Event `SetupKeyRotated` | NetBird ne stocke que `base64(sha256(clé))` et n'expose que les 5 premiers caractères. Une valeur perdue est irrécupérable, donc le seul moyen de la retrouver est une nouvelle clé. C'est le comportement du kit (« valeur perdue = à réémettre »). |
| D27 | À l'import et à chaque passage, les 5 premiers caractères de la valeur de la cible sont comparés au préfixe renvoyé par `GET /setup-keys/{id}` (`831F6****`). Si ce n'est pas le même : `SetupKeyValueMismatch`, bloquant, sans rotation automatique. | Le préfixe ne prouve rien (une collision par million environ), mais il attrape l'erreur courante : un CR importé avec le `remoteId` d'une autre clé, ou un chemin Vault interverti. Refuser vaut mieux que réécrire. L'exploitant tranche par `rotate-secret`. |
| D16 | Bootstrap par le Service interne, avant toute exposition ; NetworkPolicy qui n'ouvre `/api/setup` qu'à l'opérateur tant que `status.bootstrap != Done` | `POST /api/setup` est **sans authentification** et ne marche qu'une fois. Le premier qui l'appelle devient propriétaire. Pas d'Ingress avant le bootstrap ferme cette course. |
| D17 | Le PAT renvoyé par `/api/setup` est écrit dans un Secret **avant** toute autre étape (write-ahead), puis supprimé à la fin du bootstrap | `/api/setup` n'est pas rejouable. Un crash entre la réponse et l'écriture du jeton de service laisserait une instance sans accès. Si `setup_required: false` et aucun jeton n'est connu : `BootstrapLost`, bloquant, avec un runbook (*Exploitation*). |
| D18 | `NB_SETUP_PAT_ENABLED=true` posé sur le serveur géré | C'est le seul chemin non interactif pour obtenir un PAT au setup. Sans lui, `/api/setup` crée le propriétaire mais pas de jeton. |
| D19 | Serveur combiné `netbirdio/netbird-server`, pas le chart officiel en composants séparés | C'est l'architecture recommandée par `getting-started.sh`, et celle de weebo5 aujourd'hui. Un seul pod (HA = Enterprise), une seule URL. Le chart officiel 2.0 déploie management, signal et relay séparés. |
| D20 | Ingress générique (`className`, annotations, et annotations propres au Service gRPC) ; l'exploitant peut aussi dire `ingress: none` et garder sa propre IngressRoute | Les flux gRPC de NetBird demandent du h2c et des délais désactivés. Chez Traefik, ça s'exprime par des annotations de Service (`serversscheme: h2c`, `serverstransport`). weebo5 garde son IngressRoute jusqu'à ce que l'Ingress rendu soit validé. |
| D21 | Pas de kind pour les peers des utilisateurs ; `NetbirdPeerSettings` (namespacé) n'**adopte** qu'un peer déjà enregistré, par nom, et n'en règle que `sshEnabled`, `loginExpiration`, `inactivityExpiration` et `approvalRequired` | Un peer s'enregistre par setup key ou par login, jamais par l'API. C'est la seule exception à « jamais d'adoption par nom » : il n'y a rien à créer, et un nom ambigu (deux peers) donne `PeerAmbiguous`. |
| D22 | `NetbirdUser` ne possède que `role` et `blocked`. Les groupes d'un utilisateur SSO viennent de la propagation JWT (`jwtGroupsEnabled`). | La propagation remplace les groupes à chaque login (même raisonnement que la RFC 0001, D5). `autoGroups` n'est exposé que sur `NetbirdServiceUser`. |
| D23 | Les routes (`/api/routes`) sont un kind de v0.1, et non une migration vers Networks | weebo5 en a une vingtaine, dont des exit nodes (`0.0.0.0/0`, `::/0`) que Networks ne remplace pas. Convertir les routes CIDR internes en Networks est une décision d'exploitation, faite après la migration. |
| D24 | Détection de dérive par relecture complète à chaque resync (5 min par défaut) ; `GET /events/audit` sert seulement de déclencheur précoce (v0.2) | Les listes ne sont pas paginées et coûtent peu. L'audit renvoie les 10 000 derniers événements sans filtre : c'est un signal, pas une source de vérité. |
| D25 | Coexistence avec l'opérateur officiel (`netbird.io`) possible, mais non visée | Il couvre l'exposition de workloads (sidecars, `ClusterProxy`, `NetworkEgress`), qu'on n'implémente pas. Il recouvre `Group`, `SetupKey` et `NetworkRouter`. Les deux sur les mêmes objets se battraient : la doc le dit, et `RemoteObjectClaimed` ne protège que nos CR. |

### La clé de chiffrement

NetBird a deux secrets de serveur, à ne pas confondre. Les références de
code sont celles de v0.84.1.

**`server.store.encryptionKey`** (env `NB_STORE_ENCRYPTION_KEY`) est une
clé AES-256-GCM (`util/crypt/crypt.go`) :

- Elle chiffre, champ par champ, l'`email` et le `name` des utilisateurs et
  des invitations, la clé de session des services du reverse proxy, l'`APIKey`
  des providers de l'Agent Network, et les noms et emails des utilisateurs
  supprimés dans la base d'activité.
- Elle sert aussi au HMAC de l'état OIDC et au défi des posture checks par
  certificat.
- Elle ne chiffre ni les PAT ni les setup keys (stockés en hash), ni les
  secrets des IdP externes (stockage Dex).
- La perdre ou la changer est **irréversible** : le chargement du compte
  échoue (`decrypt user`, `sql_store_account.go`), donc l'API, le login
  des peers et la synchro aussi. Les noms et emails sont perdus.

**`server.authSecret`** (env `NB_AUTH_SECRET`) signe les credentials
temporaires du relay (HMAC, TTL de 12 h). Rien n'est stocké avec : le
changer ne coûte que des reconnexions au relay.

**Dans weebo5**, les deux valent `${NETBIRD_DATASTORE_ENCRYPTION_KEY}`,
substituée dans `config.yaml` depuis `vpn-auth/datastoreEncryptionKey`
(Vault `mv/vpn/auth`). La reprise (phase 4b) pointe donc les deux clés de
`keysSecretRef` sur cette même valeur. Séparer ensuite `authSecret` ne
coûte rien, et permet de le faire tourner sans toucher au store. Une copie
de `encryptionKey` hors du cluster reste la seule protection contre sa
perte : elle est déjà dans Vault.

`NB_IDP_SESSION_COOKIE_ENCRYPTION_KEY` (cookies de session de l'IdP
embarqué) suit la même règle que `authSecret` : générée une fois, et la
perdre ne fait que déconnecter les sessions du dashboard.

### Couverture de l'API

Inventaire de l'OpenAPI v0.84.1 (`shared/management/http/api/openapi.yml`).
« v0.x » est la release qui l'apporte. « — » veut dire non couvert, avec la
raison.

| Tag API | Endpoints | Kind / usage | Version |
| --- | --- | --- | --- |
| Instance | `GET /instance`, `GET /instance/version`, `POST /setup` | Bootstrap (mode géré), contrôle de version (D13) | v0.1 (version), v0.4 (setup) |
| Accounts | `GET /accounts`, `PUT /accounts/{id}` (`settings`, `onboarding`) | `NetbirdAccountSettings` (cluster, singleton par instance) | v0.1 |
| DNS settings | `GET/PUT /dns/settings` | dans `NetbirdAccountSettings.spec.dns.disabledManagementGroups` | v0.1 |
| Identity Providers | CRUD `/identity-providers` (`oidc`, `zitadel`, `entra`, `google`, `okta`, `pocketid`, `microsoft`, `adfs`) | `NetbirdIdentityProvider` (cluster), `clientSecretRef` | v0.1 |
| Groups | CRUD `/groups` | `NetbirdGroup` (cluster). `peers[]` et `resources[]` ne sont pas possédés : l'appartenance vient des setup keys, des réseaux et du JWT | v0.1 |
| Setup Keys | CRUD `/setup-keys` | `NetbirdSetupKey` + `secretTargets` | v0.1 |
| Policies | CRUD `/policies` (règles embarquées, `sourcePostureChecks`, `sourceResource`/`destinationResource`, `authorized_groups`) | `NetbirdPolicy` | v0.1 |
| Routes | CRUD `/routes` | `NetbirdRoute` | v0.1 |
| Nameservers | CRUD `/dns/nameservers` | `NetbirdNameserverGroup` | v0.1 |
| Networks | CRUD `/networks`, `/networks/{id}/resources`, `/networks/{id}/routers` | `NetbirdNetwork` (D6) | v0.1 |
| Posture Checks | CRUD `/posture-checks` | `NetbirdPostureCheck` (cluster) | v0.2 |
| Geo Locations | `GET /locations/countries[/…/cities]` | validation d'un `geoLocationCheck` à l'admission (lecture seule) | v0.2 |
| DNS Zones | CRUD `/dns/zones`, `/dns/zones/{id}/records` | `NetbirdDnsZone`, records embarqués comme D6 | v0.2 |
| Users | CRUD `/users`, `invite`, `approve`, `reject`, `password` | `NetbirdUser` (D22) ; `NetbirdServiceUser` (`isServiceUser: true`, `role`, `autoGroups`) | v0.2 |
| Invites | `/users/invites…` | `NetbirdUser.spec.invite: true` crée un lien publié par `secretTargets` | v0.2 |
| Tokens (PAT) | `GET/POST/DELETE /users/{id}/tokens` | `NetbirdAccessToken` (PAT d'un `NetbirdServiceUser`, rotation avant expiration, `secretTargets`). Utilisé aussi en interne (D11) | v0.2 |
| Peers | `GET/PUT/DELETE /peers`, `accessible-peers`, `temporary-access` | `NetbirdPeerSettings` (D21) ; `accessible-peers` sert au diagnostic (`kubectl netbird`, *Travaux futurs*) | v0.2 |
| Events | `GET /events/audit` | Déclencheur de dérive (D24) | v0.2 |
| Reverse proxy | `/reverse-proxies/{services,domains}` | `NetbirdProxyService`, `NetbirdProxyDomain` | v0.5 |
| Reverse proxy | `/reverse-proxies/{clusters,proxy-tokens}` | clusters en lecture (`targetCluster` validé) ; `proxy-tokens` publiés par `secretTargets` pour un `netbirdio/reverse-proxy` géré | v0.5 |
| Events | `GET /events/proxy` | — (journaux d'accès : lecture, pas de configuration) | — |
| Jobs | `/peers/{id}/jobs` | — (`x-experimental`) | — |
| Agent Network | `/agent-network/{settings,providers,policies,guardrails}` | `NetbirdAgentNetwork{Settings,Provider,Policy,Guardrail}`, si le spike confirme que c'est disponible en self-hosted | v0.6 |
| Cloud | Billing, MSP, IdP sync / SCIM, EDR, Event streaming, `network-traffic` | — (`x-cloud-only`) | — |

#### Correspondance avec le provider Terraform

Le provider `netbirdio/netbird` v0.0.11 (2026-10-30) a 24 ressources et 25
data sources. Toutes les ressources ont un équivalent, sauf `scim`
(intégration réservée au Cloud). Les data sources deviennent des
**références externes** (`{external: <nom>}`, lecture seule, résolues en ID
à chaque passage, D4), et non des kinds.

| Ressource Terraform | Kind | Version | Écart avec Terraform |
| --- | --- | --- | --- |
| `netbird_account_settings` | `NetbirdAccountSettings` | v0.1 | `peer_approval_enabled` non exposé (Cloud) |
| `netbird_dns_settings` | `NetbirdAccountSettings.spec.dns` | v0.1 | même singleton |
| `netbird_identity_provider` | `NetbirdIdentityProvider` | v0.1 | `clientSecret` par Secret, comparé par hash |
| `netbird_group` | `NetbirdGroup` | v0.1 | `peers`/`resources` non possédés |
| `netbird_setup_key` | `NetbirdSetupKey` | v0.1 | valeur publiée par `secretTargets` ; import sans rotation (D14) |
| `netbird_policy` | `NetbirdPolicy` | v0.1 | |
| `netbird_route` | `NetbirdRoute` | v0.1 | |
| `netbird_nameserver_group` | `NetbirdNameserverGroup` | v0.1 | |
| `netbird_network` + `_resource` + `_router` | `NetbirdNetwork` | v0.1 | un seul CR (D6) |
| `netbird_posture_check` | `NetbirdPostureCheck` | v0.2 | |
| `netbird_dns_zone` + `netbird_dns_record` | `NetbirdDnsZone` | v0.2 | records embarqués |
| `netbird_user` | `NetbirdUser` / `NetbirdServiceUser` | v0.2 | D22 |
| `netbird_token` | `NetbirdAccessToken` | v0.2 | rotation avant expiration (Terraform : jamais) |
| `netbird_peer` | `NetbirdPeerSettings` | v0.2 | adoption par nom (D21), Terraform par ID |
| `netbird_reverse_proxy_domain` | `NetbirdProxyDomain` | v0.5 | |
| `netbird_reverse_proxy_service` | `NetbirdProxyService` | v0.5 | mots de passe, PIN et en-têtes par Secret |
| `netbird_agent_network_{settings,provider,policy,guardrail}` | `NetbirdAgentNetwork*` | v0.6 | sous réserve du self-hosted ; `apiKey` par Secret |
| `netbird_scim` | — | — | Cloud |

| Data source Terraform | Référence externe |
| --- | --- |
| `group`, `posture_check` | `{external: <nom>}`, sûr : nom unique côté serveur |
| `network`, `nameserver_group`, `policy`, `identity_provider`, `setup_key`, `route`, `network_resource`, `network_router`, `dns_zone`, `dns_record`, `reverse_proxy_*`, `agent_network_*` | `{externalId: <id>}` seulement : nom non unique, une résolution par nom serait ambiguë |
| `user`, `token` | `{external: <email>}` pour un utilisateur (email unique) |
| `peer`, `peers` | sélecteur de `NetbirdPeerSettings` (`peerName`) ; le filtre multi-critères de `peers` n'a pas d'usage en CR |
| `account_settings`, `dns_settings`, `reverse_proxy_clusters` | lus dans le status de l'instance (`networkRange`, `dnsDomain`, clusters) |

Ce que l'opérateur fait de plus que Terraform : la boucle de dérive, le
bootstrap, la rotation des jetons et la publication des secrets avec owner.
Ce qu'il fait de moins : l'import de n'importe quel objet par ID (seul
l'importer le fait, avec la garde `RemoteObjectClaimed`).

Les kinds hors API sont `NetbirdInstance`, `NetbirdLocalInstance`,
`NetbirdNamespacePolicy` et `NetbirdRoutingPeer` (v0.3 : un Deployment du
client `netbirdio/netbird` enregistré par un `NetbirdSetupKey`, qui
remplace le chart `netbird-exit-node`).

### Contrat

Groupe `netbird.weebo.io`, version `v1alpha1`. Tous les kinds ont :

- le `Status` commun (`observedGeneration`, `remoteId`, `instance`,
  `conditions`, et `lastRotation` sur les kinds qui émettent un secret) ;
- les colonnes `Ready` et `Reason` ;
- le finalizer ;
- les annotations du kit.

Les noms NetBird sont dans `spec.displayName` (défaut : `metadata.name`)
quand NetBird accepte des espaces (« Exit Node Base », « Blocky DNS »).

#### Instances

| Champ | Type (kit) | Défaut | Rôle |
| --- | --- | --- | --- |
| `url` (`external.url` sur la locale) | string | — | Base de l'API (`<url>/api`) |
| `tokenSecretRef` | `SecretKeyRef` / `LocalSecretKeyRef` | — | PAT, envoyé en `Authorization: Token`, relu à chaque appel |
| `tokenRotation` | `{enabled, renewBefore}` | `true`, `720h` | D11 ; désactivable si le PAT est fourni par un tiers |
| `tls` | `TlsOptions` / `LocalTlsOptions` | — | |
| `secretStore` | celui de forgejo | `kubernetes`, `pathPrefix: weebo-netbird` | |
| `sharedWith` / `attachNamespaces` | `SharedWith` / `AttachNamespaces` | — | locale seulement |
| `managed` | `ManagedNetbird` | — | locale seulement, XOR `external` (D2) |

#### `spec.managed` (`ManagedNetbird`)

| Champ | Défaut | Rôle |
| --- | --- | --- |
| `version` | version testée de l'opérateur | tag de `netbirdio/netbird-server` ; dashboard dérivé d'une table de compatibilité, surchargeable par `dashboard.image` |
| `domain` | — | `exposedAddress`, `auth.issuer` (`https://<domain>/oauth2`), redirect URIs du dashboard |
| `owner` | — | `{email, name, passwordSecretRef?}` : sans mot de passe fourni, il est généré et publié par `owner.secretTargets` |
| `keysSecretRef` | — | Reprise : Secret existant qui porte `encryptionKey`, `authSecret` (D15). Absent : générés |
| `store` | `{engine: Sqlite, persistence: {size: 1Gi}}` | `Sqlite` (PVC sur `dataDir`, ou `existingClaim` pour une reprise) ou `Postgres` (`dsnSecretRef`, un par store : `store`, `activity`, `auth`, `accessLog`) |
| `auth` | — | `localAuthDisabled`, `mfa`, `cliRedirectURIs` (défaut `http://localhost:53000/`), `signKeyRefreshEnabled` |
| `trustedProxies` | `[]` | `reverseProxy.trustedHTTPProxies` |
| `stun` | `{port: 3478, service: {type: LoadBalancer}}` | Service UDP, annotations (Cilium LB-IPAM) |
| `relay` / `signal` | intégrés | surcharge vers des relays externes (`relays.addresses`), non utilisée par weebo5 |
| `ingress` | absent | D20 ; `none` explicite possible |
| `metrics` | `{serviceMonitor: false}` | port 9090 ; `ServiceMonitor` en option |
| `networkPolicy` | activée | ingress HTTP depuis `ingressFrom` et l'opérateur ; `/api/setup` réservé à l'opérateur avant bootstrap (D16) |
| `resources`, `nodeSelector`, `tolerations`, `affinity`, `podAnnotations`, `extraEnv`… | — | même forme que `batlehub ManagedInstance` |

Le status du mode géré porte `bootstrap` (`Pending` | `SetupDone` |
`Done` | `Lost`), `version` (lue par l'API), `url` et `configHash`.

#### Kinds de configuration (résumé des champs possédés)

| Kind | Portée | Champs (camelCase) | Notes |
| --- | --- | --- | --- |
| `NetbirdAccountSettings` | cluster | `networkRange`, `dnsDomain`, `peerLoginExpiration{enabled,duration}`, `peerInactivityExpiration`, `jwtGroups{enabled,claimName,allowGroups}`, `groupsPropagation`, `lazyConnection`, `autoUpdateVersion`, `regularUsersViewBlocked`, `routingPeerDnsResolution`, `dns.disabledManagementGroups` | Un seul par instance (`AccountSettingsConflict` sinon). `Orphan` forcé. Un champ absent n'est pas un avis (jamais écrit). |
| `NetbirdIdentityProvider` | cluster | `type`, `displayName`, `issuer`, `clientIdSecretRef`, `clientSecretRef` | `client_secret` non relisible : on compare un hash gardé en status, une rotation du Secret entraîne une réécriture |
| `NetbirdGroup` | cluster | `displayName` | |
| `NetbirdPostureCheck` | cluster | `description`, `checks{nbVersion, osVersion, geoLocation, peerNetworkRange, process}` | |
| `NetbirdSetupKey` | ns | `type` (`Reusable`\|`OneOff`), `expiresIn`, `usageLimit`, `ephemeral`, `allowExtraDnsLabels`, `autoGroups`, `revoked`, `secretTargets` | D10, D14 |
| `NetbirdPolicy` | ns | `displayName`, `description`, `enabled`, `sourcePostureChecks`, `rules[]{name, action, bidirectional, protocol, ports, portRanges, sources, destinations, sourceResource, destinationResource, authorizedGroups}` | D8 |
| `NetbirdRoute` | ns | `networkId`, `description`, `enabled`, `peer`\|`peerGroups`, `network`\|`domains`, `metric`, `masquerade`, `groups`, `accessControlGroups`, `keepRoute`, `skipAutoApply` | D23. `networkId` est un identifiant de HA NetBird, pas un `NetbirdNetwork` |
| `NetbirdNameserverGroup` | ns | `displayName`, `description`, `nameservers[]{ip, nsType, port}`, `groups`, `domains`, `primary`, `searchDomainsEnabled`, `enabled` | |
| `NetbirdNetwork` | ns | `displayName`, `description`, `resources[]{name, description, address, groups, enabled}`, `routers[]{name?, peer\|peerGroups, metric, masquerade, enabled}` | D6 |
| `NetbirdDnsZone` | ns | `domain`, `enabled`, `enableSearchDomain`, `distributionGroups`, `records[]{name, type, content, ttl}` | v0.2 |
| `NetbirdUser` | ns | `email`, `role`, `blocked`, `invite` | D22, v0.2 |
| `NetbirdServiceUser` | ns | `role`, `autoGroups` | v0.2 |
| `NetbirdAccessToken` | ns | `serviceUserRef`, `expiresIn` (jours), `renewBefore`, `secretTargets` | v0.2 |
| `NetbirdPeerSettings` | ns | `peerName`, `sshEnabled`, `loginExpiration`, `inactivityExpiration`, `approvalRequired` | D21, v0.2 |
| `NetbirdRoutingPeer` | ns | `instanceRef`, `setupKeyRef`, `replicas`, `image`, `mode` (`Userspace`\|`Kernel`, capacités `NET_ADMIN`…), `networkPolicy`, `resources`, `peerName` | v0.3. `Kernel` demande un namespace `privileged` : refusé si la PSA du namespace ne le permet pas (`PodSecurityRefused`) |

#### Codes de raison (`reason_codes!`)

Bloquants : `InvalidSpec`, `UnsupportedNetbirdVersion`,
`NetbirdObjectAlreadyExists` (nom de groupe ou de posture check pris),
`RemoteObjectClaimed`, `AccountSettingsConflict`, `NamespaceNotAllowed`,
`GroupNotAllowed`, `GroupAmbiguous`, `DisruptiveUpdateRefused` (D10),
`SetupKeyValueMismatch` (D27), `BootstrapLost`, `OwnedObjectConflict`,
`PodSecurityRefused`, `KeysMissing`.

Transitoires : `InstanceNotReady`, `TokenSecretMissing`, `TokenRejected`
(401/403), `RateLimited` (429, sans `Retry-After` : backoff de
l'opérateur), `GroupNotFound`, `GroupInUse`, `SecretTargetFailed`,
`PeerNotFound`, `PeerAmbiguous`, `ReferenceNotReady`, `NetbirdUnavailable`,
`Bootstrapping`, `TokenExpiringSoon` (avertissement).

Events seuls : `DriftCorrected`, `SetupKeyRotated` (D26), `TokenRotated`
(D11).

#### Webhook

Les contrôles du kit (`Admission`, `check_vault_targets`, `ScopeGuard`),
plus :

- les CIDR valides (`network`, `networkRange`, adresses de ressources) ;
- `network` XOR `domains` sur une route ;
- `peer` XOR `peerGroups` ;
- les ports dans `1..65535` et un protocole compatible (`ports` seulement
  avec `Tcp`/`Udp`) ;
- un seul `NetbirdAccountSettings` par instance ;
- le refus d'un changement de `spec.managed.keysSecretRef` ou de
  `store.engine` après bootstrap.

#### Métriques

Celles du kit (`reconcile_*`, `remote_writes_total{kind,cause}`), plus
`weebo_netbird_token_expiry_seconds{instance}` et
`weebo_netbird_bootstrap_state{instance}`.

### Architecture

Le découpage du template :

- `domain` : comparaison des champs, règles de groupes ;
- `application` : use-cases `reconcile_*`, `bootstrap`, `rotate_token`,
  `render_managed` ;
- `adapters-outbound` : client REST `netbird-client`, une crate comme
  `batlehub-client`, gateways, `KubeOwnedObjects` ;
- `adapters-inbound` : contrôleurs, webhook ;
- `importer`, `crdgen`, `operator`.

Une `RemoteGateway` par famille d'endpoints. La factory lit l'instance et
renvoie, selon `external` ou `managed`, l'URL et le jeton.

Ordre de réconciliation : chaque kind attend `Ready` sur ce qu'il
référence (`ReferenceNotReady`).

```text
Instance → AccountSettings, IdentityProvider, Group, PostureCheck
        → SetupKey, Network, Policy, Route, NameserverGroup, DnsZone, Users
        → RoutingPeer
```

La suppression d'un groupe encore référencé par NetBird renvoie une
erreur 4xx. Le finalizer la rend en `GroupInUse` et réessaie, sans
forcer.

### Constats du spike

Phase 0, mesurée contre `netbirdio/netbird-server:0.84.1` (SQLite, sous
podman). Le détail est dans `weebo-netbird:docs/spike.md`, et chaque
constat est figé par un test de contrat wiremock.
`task test:live-netbird` rejoue le CRUD de chaque kind v0.1 (l'IdP excepté,
car son issuer doit être joignable), le renouvellement du PAT et l'import.

- **Bootstrap** : `POST /api/setup` avec `create_pat` renvoie un PAT
  (`nbp_…`) une seule fois, puis répond `412`. `GET /api/instance/version`
  demande une authentification. `Authorization: Token` et `Bearer`
  acceptent tous deux un PAT.
- **D9 confirmée** : un `PUT` remplace l'objet entier et remet à zéro les
  champs omis (`skip_auto_apply` d'une route, réglages du compte). Les
  champs inconnus envoyés sont ignorés : lire, modifier, puis renvoyer est
  sûr. Le client garde tous les champs inconnus.
- **Policies** : des `ports` avec le protocole `all` sont refusés (`422`),
  tout comme `destinations: []` à côté d'une `destinationResource`. Le
  client omet donc les listes vides.
- **Routes** : `network` et `domains` ensemble sont refusés (`422`). Une
  route par domaine relit un réseau factice `192.0.2.0/32`. `network_id`
  fait de 1 à 40 caractères.
- **Networks** : les noms de ressources sont uniques **sur tout le
  compte**, pas par réseau. Une adresse d'hôte relue est normalisée
  (`10.0.0.1/32`), et la comparaison de dérive normalise aussi. Supprimer
  un réseau supprime ses ressources et ses routers.
- **Nameservers** : noms uniques, sans distinction de casse.
- **Réglages DNS** : `PUT {}` répond `404` ; le corps doit porter
  `disabled_management_groups`.
- **Groupes** : supprimer un groupe absent répond `400 "not found"`, et non
  `404`. Supprimer un groupe encore référencé répond `400 "linked"`
  (`GroupInUse`).
- **Setup keys** : une clé sans expiration relit
  `expires: 0001-01-01…`, lu comme « aucune ». Voir aussi D10 et D27.
- **Importer** (binaire `weebo-netbird-importer [--dry-run] [--rotate]
  [-n <ns>] [--vault-jwt-file <token>]`) : il lit l'ID NetBird dans
  l'annotation `netbird.weebo.io/import-pending: "<id>"`. Avant d'adopter,
  il simule la réconciliation sans rien écrire et en rapporte la dérive.
  Il ne refuse que ce que l'opérateur ne pourrait pas corriger. Les
  routers, que NetBird ne nomme pas, sont appariés dans l'ordre de la
  liste. L'IdP signale toujours une dérive de `clientSecret` (jamais
  relu), que le premier passage envoie une fois. Vérifié en live : 7 objets
  créés par l'API puis importés, tous `Ready`, mêmes IDs, même valeur de
  setup key, et aucune écriture distante ensuite.
- **Écart au kit** : une cible de setup key peut nommer sa clé de Secret
  (`key`, `NB_SETUP_KEY` par défaut ; weebo5 utilise
  `KUBERNETES_SETUP_KEY`). C'est une surcouche de l'opérateur, puisque le
  `SecretTarget` du kit n'a pas de champ `key`.

## Sécurité

- **PAT de l'opérateur = admin du compte.** NetBird n'a pas de rôle plus
  fin pour l'API. Le Secret est lisible par l'opérateur seul (RBAC du
  chart), jamais par Vault, et il est renouvelé (D11).
- **`/api/setup` non authentifié** : D16 et D17. En mode externe, il n'est
  jamais appelé.
- **Entrer dans un groupe = un privilège** : D7. La `NetbirdNamespacePolicy`
  de weebo5 réserve `weebo_admin`, `weebo_user`, `exit-node-*`, `lab*` et
  `home-assistant` au namespace `vpn`.
- **Setup keys** : publiées avec owner, jamais dans un status ni un Event.
  Une clé `Reusable` sans expiration (le cas de toutes celles de weebo5)
  équivaut à un accès permanent au groupe. Le webhook émet un avertissement
  quand `expiresIn: 0` et `ephemeral: false` sont combinés.
- **Clés du store** (D15) : `force-orphan`, et une sauvegarde recommandée
  hors cluster (Vault), car les perdre est irréversible.
- **Rate limiting** : désactivé par défaut côté NetBird. S'il est activé
  (`NB_API_RATE_LIMITING_*`, 6 req/min par défaut avec un burst de 500), le
  PAT de l'opérateur peut se faire limiter. L'opérateur ne contourne pas la
  limite (pas de `User-Agent: terraform`, qui l'exempte) : il rend
  `RateLimited` et réessaie avec un backoff.

## Exploitation

- **Runbook `BootstrapLost`** : se connecter au dashboard comme
  propriétaire (mot de passe du Secret `owner`), créer à la main un PAT
  pour `weebo-netbird-operator`, le poser dans `netbird-operator-token`,
  puis retirer l'annotation `netbird.weebo.io/bootstrap-lost`.
- **Upgrade (mode géré)** : changer `managed.version`. L'opérateur refuse
  une version hors de sa plage. Les migrations de schéma NetBird ne
  reviennent pas en arrière : snapshot du PVC (ou dump Postgres) avant le
  changement, par l'exploitant (*Travaux futurs* : hook de snapshot).
- **Reprise après sinistre (mode géré)** : on réapplique l'instance avec
  les mêmes `keysSecretRef`. Sans le store d'origine, NetBird repart vide :
  l'opérateur rebootstrappe et recrée tous les objets à partir des CR. Les
  setup keys changent et sont republiées, les exit nodes redémarrent, et
  les utilisateurs refont un login (nouvelles IP de peer). C'est
  l'argument « facile à reconstruire » du Readme, rendu vrai.
- **Docs** : site `@weebo/operator-docs`, page par CRD, recette
  « migrer depuis Terraform ».

## Plan de migration de weebo5

Chaque étape est un commit weebo5 réversible. La ressource Terraform n'est
retirée (`terraform state rm` puis suppression du `.tf`) qu'une fois le CR
`Ready`.

| Phase | Contenu | Sortie |
| --- | --- | --- |
| 0 — Préparation | Vérifier l'état réel du Job. Décider du sort de `lab-machine.tf` (brouillon hors kustomization : à traduire en CR directement, ou à jeter). Lister les IDs (`terraform state list/show` → table nom→ID). Spike : tests de contrat du client contre `netbird-server:0.84.1` (setup, PAT, CRUD de chaque kind v0.1, sémantique du `PUT`). Utilisateur de service `weebo-netbird-operator` et son PAT. | Table d'import, client validé |
| 1 — Opérateur v0.1 | Dépôt généré, kinds v0.1, chart, docs. Déployé dans weebo5 (`vpn`), `NetbirdInstance weebo5` en mode externe, `NetbirdNamespacePolicy`. | Opérateur `Ready`, aucun objet encore |
| 2a — Groupes | `NetbirdGroup` × 6 (`exit-node-base`, `exit-node-user`, `home-assistant`, `lab`, `rift-ci`, `rift-s3`) en `import-pending` ; `weebo_admin`/`weebo_user` restent `external` (D4) | `group.tf` réduit aux `data` |
| 2b — Réglages | `NetbirdAccountSettings` (`networkRange: 100.64.0.0/16`, `dnsDomain: batleforc.int`, JWT groups), `NetbirdIdentityProvider` « Batleforc SSO » (`clientSecretRef` → ExternalSecret `vpn-auth`) | `main.tf` et `idp.tf` sans ressource NetBird |
| 2c — Setup keys | 5 clés reprises **sans rotation** : l'importer pose l'owner sur les chemins Vault existants, et le préfixe est vérifié (D14, D27). Aucun redémarrage, et le secret GitHub de rift-ci ne bouge pas. | plus aucun `vault_kv_secret_v2` |
| 2d — Policies, routes, DNS, réseau | 5 `NetbirdPolicy`, 16 `NetbirdRoute` (avec `keepRoute: true`, le défaut du provider), 2 `NetbirdNameserverGroup`, 1 `NetbirdNetwork` (rift-s3) | `terra-map/` vide |
| 2e — Fin de Terraform | Suppression de l'Application `terra-vpn`, du Job, du PVC, de `TERRAFORM_TOKEN` (PAT révoqué) | |
| 3 — Exit nodes (v0.3) | `NetbirdRoutingPeer` pour `exit-node-base` et `exit-node-user`, en parallèle du chart, puis bascule ; netpol du chart reprise dans `networkPolicy` | chart `netbird-exit-node` retiré |
| 4a — Mode géré, à blanc (v0.4) | Instance gérée neuve sur un cluster de test (envtest/kind, puis le lab weebo-si) : bootstrap, IdP Authentik, mêmes CR que weebo5 | Bootstrap reproductible prouvé |
| 4b — Mode géré, reprise de weebo5 | `NetbirdLocalInstance netbird` dans `vpn` avec `keysSecretRef: vpn-auth`, `store.persistence.existingClaim` = PVC actuel, `bootstrap: Adopt` (jeton existant), `ingress: none` au départ. Scale à 0 de `netbird-app`, puis démarrage géré sur le même PVC | Chart `1.helm/netbird` et Application `netbird-app` retirés ; plus tard, l'IngressRoute aussi |

Retour arrière : jusqu'à 2e, réappliquer le `.tf` et faire un
`terraform import` par ID (la table de la phase 0). En 4b, rescaler
`netbird-app`, car le PVC et les clés n'ont pas changé.

## Alternatives considérées

- **Garder Terraform, en faire un vrai contrôleur** (tofu-controller,
  Crossplane `provider-terraform`) : on garde une boucle, mais pas de
  `secretTargets` avec owner, ni d'allow-list par namespace, ni le
  bootstrap. C'est une brique de plus, hors des conventions des
  opérateurs.
- **Crossplane + provider upjet généré depuis le provider Terraform** :
  dépend du provider (0.0.x, rythme lent), et rien ne couvre le
  déploiement ni le bootstrap.
- **L'opérateur officiel `netbirdio/kubernetes-operator`** : il ne gère ni
  le serveur, ni les utilisateurs, PAT, IdP, DNS, routes, posture checks ou
  réglages du compte, et il est hors du kit. Il reste complémentaire pour
  l'exposition de workloads (D25).
- **Chart officiel + opérateur de config seul (sans mode géré)** : le
  chart déploie les composants séparés, pas le serveur combiné (D19), et ne
  bootstrappe pas.
- **Un kind par ressource et par router de réseau** : rejeté en v1 (D6).

## Inconvénients et risques

- **API sans garantie de stabilité** (D1, D13) : chaque release NetBird
  demande une passe des tests de contrat avant d'élargir la plage
  supportée.
- **Mode géré = responsabilité des données** : une erreur dans la gestion
  des clés (D15) ou du PVC est irréversible. D'où la reprise par
  référence, et jamais par copie.
- **Bootstrap unique** (D17) : un cas de crash reste couvert par un
  runbook manuel.
- **Setup key perdue** (D26) : si la valeur disparaît de Vault, la seule
  réparation est une nouvelle clé, donc un redémarrage des exit nodes et
  une coupure courte du VPN pour qui sort par eux.
- **Un PAT admin** : le compromettre, c'est compromettre le VPN.

## Questions ouvertes

| # | Question |
| --- | --- |
| Q1 | **Tranchée (spike)** : non. `server.auth.owner` désactive `/api/setup` et ne donne aucun PAT. Le bootstrap du mode géré garde `/api/setup` avec `create_pat` (D17, D18). |
| Q2 | **Tranchée (spike)** : `429` sans `Retry-After` (backoff de l'opérateur). `User-Agent: terraform-provider-netbird` est exempté ; l'opérateur ne l'utilise pas. Le `client_secret` d'un IdP n'est jamais relu, et un `PUT` sans lui le conserve : on compare un hash gardé en status. |
| Q3 | Postgres (CNPG) ou SQLite pour weebo5 en mode géré ? SQLite suffit à une réplique, mais Postgres reprend les sauvegardes existantes. |
| Q4 | Faut-il convertir les routes CIDR internes (lab, DNS) en Networks après la migration (D23) ? |
| Q5 | La `NetbirdNamespacePolicy` doit-elle aussi borner les CIDR des routes et des ressources par namespace (dimension `networks`) ? |
| Q6 | Le lab weebo-si (`2.helm/netbird-exit-node`) passe-t-il par le même opérateur, sur la même instance ? |
| Q7 | Lien Authentik → NetBird (un groupe Authentik donne un `NetbirdGroup` attendu) : brique de liaison (RFC 0002) ou rien, la propagation JWT suffisant ? |
| Q8 | L'Agent Network et le reverse proxy sont-ils complets en self-hosted (non marqués `x-cloud-only`, mais le tag de l'Agent Network n'est pas déclaré dans la spec) ? |
| Q9 | Après un import, une annotation `import-pending` remise par Argo CD remet le CR en pause. L'opérateur doit-il l'ignorer dès que `status.remoteId` existe, avec un Event d'avertissement ? (proposé : oui) |
| Q10 | L'importer joint Vault depuis l'extérieur avec un token de ServiceAccount (`--vault-jwt-file`, `kubectl create token …`). Suffisant pour une migration ponctuelle, ou faut-il un Job dans le cluster ? (proposé : le CLI suffit pour weebo5) |

## Travaux futurs

- Déploiement géré de `netbirdio/reverse-proxy` (`spec.managed.reverseProxy`).
- Hook de snapshot avant upgrade (VolumeSnapshot ou dump).
- Plugin `kubectl netbird` (`accessible-peers`, état des peers).
- `NetbirdRoutingPeer` en sidecar, si l'opérateur officiel n'est pas
  adopté.
- Remonter au template une variante « gérée » (`plan.md`, *À faire*).

## Plan d'implémentation

Les versions v0.2.0 et v0.3.0 sont parties sur d'autres changements que
ceux prévus au départ. Les lots restants n'ont donc plus de numéro.
Ailleurs dans cette RFC, les étiquettes d'origine désignent ces lots : v0.2
(kinds restants), v0.3 (routing peers), v0.4 (mode géré), v0.5 et v0.6
(reverse proxy, Agent Network).

1. **Phase 0** (spike) : client `netbird-client`, tests de contrat, Q1 et
   Q2. *Fait.*
2. **Premier périmètre** : kinds Group, SetupKey, Policy, Route,
   NameserverGroup, Network, AccountSettings, IdentityProvider ; instance
   externe, rotation du PAT, policy, webhook, docs, importer. *Publié* :
   v0.1.0 (2026-12-04), v0.2.0 (2026-12-07, une règle `Deny` vise aussi le
   nom NetBird d'un groupe), v0.3.0 (2026-12-14, NetBird 0.85).
3. **Phases 1 à 2e sur weebo5** : les CR, la policy Vault et la procédure
   sont écrits (`1.argo/netbird`, désactivés par défaut). Répétition locale
   du 2026-12-14, à partir du Terraform de weebo5 : 37 objets repris,
   tous `Ready`, NetBird et Vault inchangés. *Reste à lancer.*
4. **Kinds restants** : PostureCheck, DnsZone, User, ServiceUser,
   AccessToken, PeerSettings, déclencheur d'audit.
5. **Routing peers** : `NetbirdRoutingPeer`. Puis phase 3.
6. **Mode géré** (rendu, clés, bootstrap, adoption, upgrade). Puis phases
   4a et 4b.
7. **Plus tard** : `NetbirdProxyDomain`, `NetbirdProxyService`, proxy
   tokens ; `NetbirdAgentNetwork*`, si Q8 le confirme.
8. `Implemented` quand les critères de *Une fois en place* sont vérifiés
   sur weebo5.

## Références

- OpenAPI v0.84.1 :
  <https://raw.githubusercontent.com/netbirdio/netbird/v0.84.1/shared/management/http/api/openapi.yml>
- Bootstrap : `management/server/instance/setup_service.go`,
  `management/server/user.go` (`CreatePAT`)
- Serveur combiné : `combined/config.yaml.example`,
  `infrastructure_files/getting-started.sh`
- Rate limiting : `shared/ratelimit/rate_limiter.go`
- Opérateur officiel : <https://github.com/netbirdio/kubernetes-operator>
  (v0.9.0)
- Chart officiel : <https://github.com/netbirdio/helms> (chart 2.0.0)
- Provider Terraform : <https://github.com/netbirdio/terraform-provider-netbird>
- weebo5 : `1.argo/helm/vpn`, `1.argo/terra/vpn/terra-map`,
  `1.helm/netbird`, `1.helm/netbird-exit-node`
- RFC 0001 (Stalwart) pour les conventions reprises, `docs/plan.md`
  (v0.17.0 : socle « workload géré »)

## Changelog

- 2026-12-04 : création (Draft).
- 2026-12-04 : `lab-machine.tf` hors kustomization (pas de doublon) ; import des setup keys sans rotation (D14, D26, D27) ; section *La clé de chiffrement* ; correspondance complète avec le provider Terraform v0.0.11 (reverse proxy v0.5, Agent Network v0.6).
- 2026-12-04 : résultats du spike et de l'implémentation v0.1.0. Section *Constats du spike* ; Q1 et Q2 tranchées ; D3, D10, D11 et D14 précisées (D14 s'appuie sur le kit v0.36.0) ; codes de raison ajoutés ; importer avancé en v0.1.0 ; Q9 et Q10 ouvertes ; base passée au kit v0.36.0.
- 2026-12-14 : weebo-netbird v0.3.0 publié (NetBird 0.84 et 0.85) ; statut, releases et plan d'implémentation remis à jour, les lots restants n'ont plus de numéro de version ; migration de weebo5 écrite et répétée en local, comptes de la phase 2d corrigés (5 policies, 16 routes).
