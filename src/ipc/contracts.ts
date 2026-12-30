import { z } from "zod";

const text = z.string().min(1);
const uint = z.int().nonnegative();
const releaseSeq = z.int().min(1);
const channel = z.string().regex(/^[a-z0-9][a-z0-9_-]{0,63}$/);
const sha256 = z.string().length(64).regex(/^[0-9a-f]{64}$/);
const device = /^(?:CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[1-9¹²³]) *(?:\.|$)/i;
const path = text.refine((value) =>
  !/[\\:<>"|?*\u2028\u2029]|\p{Cc}/u.test(value) &&
  value.split("/").every((part) => part !== "" && !/[. ]$/.test(part) && !device.test(part)),
);
export const url = text.refine((value) =>
  /^https:\/\/[^@/?#\s\\]+(?:[/?][^#\s\\]*)?$/.test(value),
).pipe(z.url({ protocol: /^https$/ }));
const loader = z.strictObject({ id: z.literal("fabric-loader"), version: text.max(128) });
const file = { path, size: uint, sha256 };
const schemaVersion = z.literal(1);
// Rust limits metadata by Unicode scalar, not UTF-16 code unit.
const field = (max: number) => z.string().max(max * 2).refine(s => [...s].length <= max);
export const installedModsSchema = z.strictObject({
  schemaVersion,
  items: z.array(z.strictObject({
    kind: z.enum(["official", "optional"]),
    category: z.enum(["mod", "config", "resourcepack", "other"]),
    path: path.max(1024), sizeBytes: uint, verified: z.boolean(),
    name: field(260).min(1), id: field(128), version: field(128),
    description: field(512), authors: z.array(field(80)).max(8),
  }).refine(item => item.kind === "official" || (!item.verified && item.category === "mod"))).max(10000),
});
const local = { schemaVersion, profileId: text, revision: uint };

export const manifestSchema = z.strictObject({
  schemaVersion,
  channel,
  profileId: z.literal("tucano-cobblemon"),
  releaseSeq,
  version: text.max(128),
  minecraft: text.max(128),
  loader,
  files: z.array(z.strictObject({ ...file, path: path.max(1024), url: z.string().max(4096).pipe(url) })).min(1).max(10000),
});

export const inventorySchema = z.strictObject({
  ...local,
  profileId: z.literal("tucano-cobblemon"),
  channel,
  releaseSeq,
  version: text,
  manifestSha256: sha256,
  files: z.array(z.strictObject(file)),
});

export const sidemodsSchema = z.strictObject({
  ...local,
  items: z.array(z.strictObject({
    modId: text,
    version: text,
    originId: text,
    path,
    sha256,
    enabled: z.boolean(),
    dependencies: z.array(text),
  })),
});

export const nicknameSchema = z.string().regex(/^[A-Za-z0-9_]{3,16}$/);
export const settingsSchema = z.strictObject({
  ...local,
  ramGiB: uint.positive(),
  selectedAccountId: text.optional(),
  offlineHistory: z.array(nicknameSchema),
  headsEnabled: z.boolean(),
  quickPlay: z.boolean(),
});

export const sessionStatusSchema = z.enum(["ready", "needs_reauth"]);
const identity = { id: z.uuid(), nick: nicknameSchema, createdAt: uint, updatedAt: uint };
const accountSchema = z.discriminatedUnion("kind", [
  z.strictObject({ ...identity, kind: z.literal("offline"), uuid: z.uuid({ version: "v3" }),
    ownsJava: z.null(), status: z.literal("ready") }),
  z.strictObject({ ...identity, kind: z.literal("microsoft"), uuid: z.uuidv4(),
    ownsJava: z.literal(true), status: sessionStatusSchema }),
]);
export const accountsSchema = z.strictObject({
  accounts: z.array(accountSchema), activeAccountId: z.uuid().nullable(),
  microsoftConfigured: z.boolean(), settingsRevision: uint,
}).refine(({ accounts, activeAccountId }) =>
  new Set(accounts.map(a => a.id)).size === accounts.length &&
  (activeAccountId === null || accounts.some(a => a.id === activeAccountId)));
export const deviceLoginSchema = z.strictObject({
  flowId: z.uuid(), userCode: z.string().regex(/^[A-Za-z0-9-]{1,32}$/),
  verificationUri: url.refine(value => {
    const uri = new URL(value);
    return !uri.port && ["microsoft.com", "www.microsoft.com", "login.microsoftonline.com", "login.live.com"].includes(uri.hostname);
  }),
  expiresIn: uint.positive(), interval: uint.positive(),
});
export type Account = z.infer<typeof accountSchema>;
export type Accounts = z.infer<typeof accountsSchema>;
export type DeviceLogin = z.infer<typeof deviceLoginSchema>;

export const publicErrorSchema = z.strictObject({
  code: text,
  message: text,
  retryable: z.boolean(),
  jobId: text.optional(),
});

export const jobSnapshotSchema = z.strictObject({
  jobId: text,
  seq: uint,
  phase: z.enum([
    "idle", "verifying", "downloading", "committing", "starting",
    "playing", "cancelling", "cancelled", "completed", "failed",
  ]),
  bytesDone: uint,
  bytesTotal: uint.optional(),
  filesDone: uint,
  error: publicErrorSchema.optional(),
});

export const profileRequestSchema = z.strictObject({
  profileId: z.literal("tucano-cobblemon"),
});

export const profileSnapshotSchema = profileRequestSchema.extend({
  minecraft: text.max(128),
  loader,
  cobblemon: text,
  revision: uint,
  activeJobs: z.array(jobSnapshotSchema),
});

export type Manifest = z.infer<typeof manifestSchema>;
export type Inventory = z.infer<typeof inventorySchema>;
export type SideMods = z.infer<typeof sidemodsSchema>;
export type Settings = z.infer<typeof settingsSchema>;
export type PublicError = z.infer<typeof publicErrorSchema>;
export type JobSnapshot = z.infer<typeof jobSnapshotSchema>;
export type ProfileRequest = z.infer<typeof profileRequestSchema>;
export type ProfileSnapshot = z.infer<typeof profileSnapshotSchema>;
