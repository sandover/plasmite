const { timeText } = require("../message");

function message(seq, time, data, { tags = [], ...meta } = {}) {
  return control({ seq: JSON.rawJSON(String(seq)), time: timeText(time), meta: { tags, ...meta }, data });
}
function control(value) {
  return Buffer.from(JSON.stringify(value) + "\n");
}

module.exports = { message, control };
