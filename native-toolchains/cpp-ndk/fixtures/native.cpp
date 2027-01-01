#include <iostream>
#include <memory>

#define LOG_PREFIX "native"

namespace com {
namespace example {

class Logger {
public:
    Logger() {}

    void log(const std::string &message) {
        std::cout << LOG_PREFIX << ": " << message << std::endl;
    }

private:
    int level_ = 0;
};

enum class LogLevel { Info, Warning, Error };

void initialize() {
    Logger logger;
    logger.log("started");
}

} // namespace example
} // namespace com

int main() {
    com::example::initialize();
    return 0;
}
