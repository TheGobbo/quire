// Types of workspace-meta.mjs, for the TypeScript configs, tests and E2E specs that import it.

export declare const repoRoot: string;

export declare function calVerToSemVer(calVer: string): string;

export declare function semVerToCalVer(semVer: string): string;

export interface WorkspaceMeta {
  /** `version` as `Cargo.toml` stores it (`YYYY.M.D[+N]`). */
  cargoVersion: string;
  /** The same version as ISO CalVer (`YYYY.MM.DD[.N]`). */
  calVer: string;
  /** GitHub repository URL, without a trailing slash. */
  repository: string;
  /** Public site origin, without a trailing slash. */
  homepage: string;
}

export declare function readWorkspaceMeta(root?: string): WorkspaceMeta;
