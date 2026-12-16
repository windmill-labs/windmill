# R

## Structure

Define a `main` function using `<-` or `=` assignment. Parameters become the script inputs:

```r
library(dplyr)
library(jsonlite)

main <- function(x, name = "default", flag = TRUE) {
    df <- tibble(x = x, name = name)
    result <- df %>% mutate(greeting = paste("Hello", name))
    return(toJSON(result, auto_unbox = TRUE))
}
```

**Important:**
- The `main` function is required
- Use `library()` to load packages — they are resolved and installed automatically, as are packages used through `pkg::fun()`, `require()` and `requireNamespace()`
- A deployed script runs with the package versions locked when it was deployed
- `jsonlite` is always available (used internally for argument parsing)
- Return values must be JSON-serializable

## Package versions

Pin a package to an exact version with a `# pin: package@version` comment, on its `library()` line or on a line of its own. A pin also applies to packages the script only uses through another package, and to `jsonlite`:

```r
library(xgboost) # pin: xgboost@1.7.8.1
# pin: Matrix@1.6-5
# pin: jsonlite@1.8.8

main <- function() {
    # ...
}
```

Packages without a pin resolve to the latest version the repository has for the worker's R version. A pinned version older than the repository's latest is built from source.

A workspace can instead fix every version in a shared `renv.lock` (workspace dependencies, language R). A script uses a named one with `# renv_lock: name`, and the workspace's default one applies to R scripts that name none; `# renv_lock:` with no name opts out of the default. Such a script runs with exactly the lock's versions, never resolved again, so a package it uses must be in that lock.

## Parameters

R types map to Windmill types:
- `numeric` → float/int
- `character` → string
- `logical` → bool (use `TRUE`/`FALSE`)
- `list` → object/dict
- `NULL` → null

Default values are inferred from the function signature:

```r
main <- function(
    name,              # required string
    count = 10,        # optional int, default 10
    verbose = FALSE    # optional bool, default FALSE
) {
    # ...
}
```

## Sharing code between scripts

`source()` another R script of the workspace by its path, absolute (`/f/folder/helpers`) or relative to the script (`./helpers`, `../shared/consts`), with or without the `.r` extension:

```r
source("./helpers")          # f/my_folder/helpers
source("/f/shared/consts")

main <- function(x) {
    clean(x)                 # defined in f/my_folder/helpers
}
```

The sourced script is the latest deployed version, read with the permissions of the job, and the packages it loads are installed with the script's own. In a flow, an inline step resolves relative paths from the flow's own path, as if it were a folder: in flow `f/team/pipeline`, `./helpers` is `f/team/pipeline/helpers` and `../helpers` is `f/team/helpers`. A string path starting with `/f/` or `/u/` must name a script; one starting with `./` or `../` that names no script, such as a file a previous flow step wrote, is left to R. Keep `main` out of the scripts you source: the last definition of `main` is the one that runs.

## Resources and Variables

Use the built-in Windmill helpers (no import needed):

```r
main <- function() {
    # Get a variable
    api_key <- get_variable("f/my_folder/api_key")

    # Get a resource (returns a list)
    db <- get_resource("f/my_folder/postgres_config")
    host <- db$host
    port <- db$port

    return(list(host = host, port = port))
}
```

## Output

Return any JSON-serializable value from `main`. The return value becomes the step result:

```r
main <- function(x) {
    # Return a scalar
    return(x + 1)

    # Or a list (becomes JSON object)
    return(list(result = x + 1, status = "ok"))
}
```

## Annotations

Control execution behavior with comment annotations:

```r
#renv_verbose = true        # Show verbose renv output during resolution
#renv_install_verbose = true # Show verbose output during package installation
#sandbox = true              # Run in nsjail sandbox (requires nsjail)
#r: 3.6                      # Fail unless the worker runs R 3.6.x
```

`#r:` takes a version prefix (`3`, `3.6` or `3.6.2`) and only checks: a run on a worker whose R does not match fails at once. Each worker runs one R, the one at `RSCRIPT_PATH`, so a script needing another R is routed with a worker tag to a worker group whose `RSCRIPT_PATH` points to it. Its dependency jobs should run there too (the worker tag, or the instance's dependency job tag): a lock resolved under another R can hold versions the requested R cannot install. On an old R, the repository's latest version of a package may no longer support it: pin the versions the script needs with `# pin:`.
