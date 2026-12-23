// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_CONTROL_FILE_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_CONTROL_FILE_H_

#include <cstdint>
#include <memory>
#include <string>
#include <string_view>

#include "base/files/file_path.h"

namespace content {
class DevToolsSocketFactory;
}

namespace ardia {

struct ControlFileError {
  std::string message;
  std::string_view step = {};
  uint32_t system_error = 0;
};

base::FilePath ControlFilePath();
void SetLiveGeneration(uint64_t generation);
ControlFileError WriteControlFile(const base::FilePath& path,
                                  const std::string& contents,
                                  uint64_t generation);
void DeleteStaleControlFile(const base::FilePath& path);
void DeleteControlFile(const base::FilePath& path);
std::unique_ptr<content::DevToolsSocketFactory> MakeLoopbackSocketFactory();

}

#endif
