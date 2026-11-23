class PlasmiteError extends Error {
  constructor(message, details = {}, cause = undefined) {
    super(message);
    this.name = "PlasmiteError";
    this.kind = details.kind;
    this.path = details.path;
    this.seq = details.seq;
    this.offset = details.offset;
    this.missing = details.missing;
    this.nextSeq = details.nextSeq;
    this.status = details.status;
    this.hint = details.hint;
    this.cause = cause;
  }
}

module.exports = { PlasmiteError };
