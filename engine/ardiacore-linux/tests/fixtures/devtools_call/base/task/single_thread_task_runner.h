#pragma once
#include "base/task/sequenced_task_runner.h"

namespace base {
using SingleThreadTaskRunner = SequencedTaskRunner;
inline constexpr int JSON_PARSE_CHROMIUM_EXTENSIONS = 0;
}
