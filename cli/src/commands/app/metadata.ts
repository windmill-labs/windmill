export type Runnable =
  | {
    name: string;
    type?: "runnableByName" | "inline";
    path?: string;
    inlineScript?: {
      content: string;
      language: string;
      lock?: string;
      cache_ttl?: number;
      id?: number;
    };
    fields?: Record<string, any>;
  }
  | {
    type: "path" | "runnableByPath";
    runType: "script" | "hubscript" | "flow" | "agent";
    path: string;
    /** The script version a `script` runnable is locked to. */
    hash?: string;
    fields?: Record<string, any>;
  };
