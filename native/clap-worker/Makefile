CXX ?= g++
CXXFLAGS ?= -std=c++17 -O2 -Wall -Wextra -Ivendor

kss-clap-worker: src/kss_clap_worker.cpp
	$(CXX) $(CXXFLAGS) src/kss_clap_worker.cpp -o $@ -ldl -lm -pthread

clean:
	rm -f kss-clap-worker
.PHONY: clean
