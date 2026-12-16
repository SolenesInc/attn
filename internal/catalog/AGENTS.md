# Command catalog

## `effect` taxonomy

Pick each command's `effect` in `content/*.yaml` by its external side effects:

- `read`: no external state change beyond caller read position or wait settlement.
- `record`: appends or replaces the caller's own work record, or messages agents or the user (including `vent`).
- `act`: everything else (default when unsure).
