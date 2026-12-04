export interface PartInfo {
  name: string;
  volume?: number;
  area?: number;
  bbox?: { min: number[]; max: number[]; size: number[] };
  triangles?: number;
  closed?: boolean;
  pieces?: number;
  genus?: number;
  problems?: string;
  empty?: boolean;
}
export interface ModelInfo {
  ok: true;
  units: string;
  parts: PartInfo[];
  asserts?: { passed: number; total: number };
  prints?: string[];
  warnings?: string[];
  text: string;
}
export interface OutputOptions {
  view?: string;
  width?: number;
  height?: number;
  edges?: boolean;
  parts?: string[];
  title?: string;
}
export declare class ClaykitError extends Error {
  info: any;
}
export declare function evaluate(source: string, files?: Record<string, Uint8Array>): ModelInfo;
export declare function loadMesh(bytes: Uint8Array, ext: string, repair?: boolean): ModelInfo;
export declare function output(format: string, opts?: OutputOptions): Buffer;
export declare function turntable(index: number, count: number, width: number, height: number, elevation: number, delayMs: number): Buffer;
export declare function lint(source: string): { ok: boolean; findings: { line: number; col: number; message: string; hint?: string }[] };
export declare function toJson(source: string): any;
export declare function spec(): string;
export declare function version(): string;
/** Handle one MCP JSON-RPC message; returns the response line and the files to write. */
export declare function mcpHandle(message: string, files?: Record<string, Uint8Array>): { response: string; writes: [string, Buffer][] };
