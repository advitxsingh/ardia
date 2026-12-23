#include <dirent.h>
#include <errno.h>
#include <signal.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <unistd.h>

#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "base/files/file_util.h"
#include "chrome/browser/ardia/ac_cli_control_file.h"
#include "content/public/browser/devtools_socket_factory.h"

#define CHECK(cond)                                                          \
  do {                                                                       \
    if (!(cond)) {                                                           \
      std::fprintf(stderr, "CHECK failed at %s:%d: %s\n", __FILE__, __LINE__, \
                   #cond);                                                   \
      std::abort();                                                          \
    }                                                                        \
  } while (0)

namespace {

constexpr uint64_t kLive = 7;
constexpr char kName[] = "ArdiaControl.json";

class Folder {
 public:
  Folder() {
    char name[] = "/tmp/ardia-control-file-XXXXXX";
    CHECK(mkdtemp(name));
    path_ = base::FilePath(name);
  }

  ~Folder() {
    Mode(0700);
    for (const std::string& name : Names()) {
      unlink(path_.Append(name).value().c_str());
    }
    rmdir(path_.value().c_str());
  }

  void Mode(mode_t mode) const {
    CHECK(chmod(path_.value().c_str(), mode) == 0);
  }

  std::vector<std::string> Names() const {
    std::vector<std::string> names;
    DIR* listing = opendir(path_.value().c_str());
    CHECK(listing);
    while (const dirent* entry = readdir(listing)) {
      const std::string name = entry->d_name;
      if (name != "." && name != "..") names.push_back(name);
    }
    closedir(listing);
    return names;
  }

  base::FilePath File(const std::string& name = kName) const {
    return path_.Append(name);
  }

  ardia::ControlFileError Write(const std::string& contents,
                                uint64_t generation = kLive) const {
    return ardia::WriteControlFile(File(), contents, generation);
  }

 private:
  base::FilePath path_;
};

std::string Read(const base::FilePath& path) {
  std::string contents;
  CHECK(base::ReadFileToString(path, &contents));
  return contents;
}

mode_t ModeOf(const base::FilePath& path) {
  struct stat info;
  CHECK(lstat(path.value().c_str(), &info) == 0);
  CHECK(S_ISREG(info.st_mode));
  return info.st_mode & 07777;
}

void Put(const base::FilePath& path, const std::string& contents, mode_t mode) {
  FILE* file = std::fopen(path.value().c_str(), "w");
  CHECK(file);
  CHECK(std::fwrite(contents.data(), 1, contents.size(), file) == contents.size());
  CHECK(std::fclose(file) == 0);
  CHECK(chmod(path.value().c_str(), mode) == 0);
}

void TestOnlyFoldersNobodyElseCanWriteToGetTheToken() {
  for (mode_t sticky : {0, 01000}) {
    for (mode_t others = 0; others <= 077; ++others) {
      const Folder folder;
      Put(folder.File(), "older", 0600);
      folder.Mode(sticky | 0700 | others);
      const ardia::ControlFileError error = folder.Write("token");
      if (others & 022) {
        CHECK(error.message.starts_with("Others can write to "));
        CHECK(error.step == "accessList");
        CHECK(error.system_error == 0);
        CHECK(Read(folder.File()) == "older");
      } else {
        CHECK(error.message.empty());
        CHECK(error.step.empty());
        CHECK(Read(folder.File()) == "token");
      }
      CHECK(ModeOf(folder.File()) == 0600);
      CHECK(folder.Names().size() == 1);
    }
  }
}

void TestTheFileIsTheOwnersWhateverTheUmaskOrTheFileItReplaces() {
  for (mode_t mask : {0, 022, 0777}) {
    const Folder folder;
    Put(folder.File(), "older", 0666);
    const mode_t previous = umask(mask);
    const ardia::ControlFileError error = folder.Write("token");
    umask(previous);
    CHECK(error.message.empty());
    CHECK(ModeOf(folder.File()) == 0600);
    CHECK(Read(folder.File()) == "token");
  }
}

void TestALinkAtThePathIsReplacedNotFollowed() {
  const Folder folder;
  const Folder elsewhere;
  Put(elsewhere.File("target"), "untouched", 0644);
  CHECK(symlink(elsewhere.File("target").value().c_str(),
                folder.File().value().c_str()) == 0);
  CHECK(folder.Write("token").message.empty());
  CHECK(ModeOf(folder.File()) == 0600);
  CHECK(Read(elsewhere.File("target")) == "untouched");
}

void TestAnotherUsersFolderIsRefused() {
  if (geteuid() == 0) return;
  const ardia::ControlFileError error = ardia::WriteControlFile(
      base::FilePath("/usr/ArdiaControl.json"), "token", kLive);
  CHECK(error.message == "/usr belongs to another user.");
  CHECK(error.step == "owner");
}

void TestAMissingFolderIsRefused() {
  const ardia::ControlFileError missing = ardia::WriteControlFile(
      base::FilePath("/nonexistent/ArdiaControl.json"), "token", kLive);
  CHECK(missing.message ==
        "Couldn't open /nonexistent: no such file or directory");
  CHECK(missing.step == "openFolder");
  CHECK(missing.system_error == ENOENT);
  CHECK(ardia::WriteControlFile(base::FilePath(), "token", kLive).step ==
        "openFolder");
}

void TestARefusedRenameNamesItsStep() {
  const Folder folder;
  CHECK(mkdir(folder.File().value().c_str(), 0700) == 0);
  const ardia::ControlFileError error = folder.Write("token");
  CHECK(error.message.starts_with("Couldn't write "));
  CHECK(error.step == "rename");
  CHECK(error.system_error == EISDIR);
  CHECK(folder.Names().size() == 1);
  CHECK(rmdir(folder.File().value().c_str()) == 0);
}

void TestARefusedCreateNamesItsStep() {
  if (geteuid() == 0) return;
  const Folder folder;
  folder.Mode(0500);
  const ardia::ControlFileError error = folder.Write("token");
  CHECK(error.step == "create");
  CHECK(error.system_error == EACCES);
  CHECK(folder.Names().empty());
}

void TestARefusedWriteNamesItsStep() {
  const Folder folder;
  rlimit previous;
  CHECK(getrlimit(RLIMIT_FSIZE, &previous) == 0);
  const rlimit none{0, previous.rlim_max};
  signal(SIGXFSZ, SIG_IGN);
  CHECK(setrlimit(RLIMIT_FSIZE, &none) == 0);
  const ardia::ControlFileError error = folder.Write("token");
  CHECK(setrlimit(RLIMIT_FSIZE, &previous) == 0);
  CHECK(error.step == "write");
  CHECK(error.system_error == EFBIG);
  CHECK(folder.Names().empty());
}

void TestAStoppedServerPublishesNothing() {
  const Folder folder;
  const ardia::ControlFileError error = folder.Write("token", kLive - 1);
  CHECK(error.message == "The control server stopped.");
  CHECK(error.step.empty());
  CHECK(folder.Names().empty());
}

void TestDeleteRemovesThePublishedFile() {
  const Folder folder;
  CHECK(folder.Write("token").message.empty());
  ardia::DeleteControlFile(folder.File());
  CHECK(folder.Names().empty());
}

}

int main() {
  ardia::SetLiveGeneration(kLive);
  TestOnlyFoldersNobodyElseCanWriteToGetTheToken();
  TestTheFileIsTheOwnersWhateverTheUmaskOrTheFileItReplaces();
  TestALinkAtThePathIsReplacedNotFollowed();
  TestAnotherUsersFolderIsRefused();
  TestAMissingFolderIsRefused();
  TestARefusedRenameNamesItsStep();
  TestARefusedCreateNamesItsStep();
  TestARefusedWriteNamesItsStep();
  TestAStoppedServerPublishesNothing();
  TestDeleteRemovesThePublishedFile();
  std::puts("control file scenarios passed");
}
